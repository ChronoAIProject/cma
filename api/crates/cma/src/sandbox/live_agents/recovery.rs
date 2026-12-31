use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::sandbox::agent_worker::{CapacityRecoveryReconnect, ReconnectAction};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentLifecycleStore, SandboxStoreError,
};
use layer2_core::AgentId;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::{LiveAgentRegistry, RegistryEntry};
use layer2_core::sandbox::{AgentRuntimeError, AgentRuntimeTarget};

#[path = "recovery/missing_port.rs"]
mod missing;

use cma_conversation_service::live_recovery_selection::{
    durable_recovery_fence, live_recovery_attachment, live_recovery_watermark,
    prune_attachment_demand, reconnect_source, reconnect_target_matches, retirement_action,
    AttachmentIdentity, AttachmentSlot, ConnectionEnd, RetirementAction,
};
use cma_conversation_service::missing_recovery::MissingRecovery;
use cma_conversation_service::scheduler_pickup::queue_backoff_pending;

const RECOVERY_RETRY_DELAY: Duration = Duration::from_secs(1);
const ON_DEMAND_ATTACHMENT_TTL: Duration = Duration::from_secs(120);

/// Tracks idle `Ready` Agents that an admitted command or interaction actively
/// needs attached, keeping freshly revived dormant slots unmaterialized until
/// demand arrives.
pub(crate) struct OnDemandAttachments {
    requested: Mutex<HashMap<AgentId, Instant>>,
    wake: Arc<Notify>,
}

impl OnDemandAttachments {
    pub(crate) fn new(wake: Arc<Notify>) -> Self {
        Self {
            requested: Mutex::new(HashMap::new()),
            wake,
        }
    }

    pub(crate) fn request(&self, agent_id: &AgentId) {
        let now = Instant::now();
        let mut requested = self
            .requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if prune_attachment_demand(requested.len()) {
            requested.retain(|_, until| demand_is_current(now, *until));
        }
        requested.insert(agent_id.clone(), now + ON_DEMAND_ATTACHMENT_TTL);
        drop(requested);
        self.wake.notify_one();
    }

    pub(crate) fn is_requested(&self, agent_id: &AgentId) -> bool {
        let now = Instant::now();
        self.requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(agent_id)
            .is_some_and(|until| demand_is_current(now, *until))
    }

    pub(crate) fn clear(&self, agent_id: &AgentId) {
        self.requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(agent_id);
    }
}

// formal: core — Compare the exact remaining duration with the existing strict deadline rule. | scheduler_pickup::queue_backoff_pending
fn demand_is_current(now: Instant, deadline: Instant) -> bool {
    let remaining = deadline
        .checked_duration_since(now)
        .map(|duration| duration.as_nanos());
    queue_backoff_pending(remaining)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveAgentAttachmentIdentity {
    pub(crate) agent_id: AgentId,
    pub(crate) conversation_id: String,
    pub(crate) runtime_generation: u64,
    pub(crate) authority_fence: u64,
    pub(crate) nonce: u64,
}

#[async_trait::async_trait]
pub(crate) trait LiveAgentConnectionLossHandler: Send + Sync {
    async fn connection_lost(&self, attachment: LiveAgentAttachmentIdentity);

    async fn missing_attachment(
        &self,
        _target: &AgentRuntimeTarget,
        _registry: &LiveAgentRegistry,
    ) {
    }

    async fn await_missing_attachment(
        &self,
        _target: &AgentRuntimeTarget,
        _registry: &LiveAgentRegistry,
        _owner: &layer2_core::agent_ownership::OwnershipToken,
    ) {
    }

    async fn publication_lost(&self, attachment: LiveAgentAttachmentIdentity, _next_fence: u64) {
        self.connection_lost(attachment).await;
    }
}

pub(crate) struct DurableAgentConnectionLossHandler {
    store: Arc<dyn AgentLifecycleStore>,
    capacity_restart: Arc<OnceLock<Arc<dyn CapacityRecoveryReconnect>>>,
    on_demand: Option<Arc<OnDemandAttachments>>,
    command_wake: Option<tokio::sync::broadcast::Sender<AgentId>>,
}

impl DurableAgentConnectionLossHandler {
    #[cfg(test)]
    pub(crate) fn with_capacity_recovery(
        store: Arc<dyn AgentLifecycleStore>,
        capacity_restart: Arc<OnceLock<Arc<dyn CapacityRecoveryReconnect>>>,
    ) -> Arc<Self> {
        Self::with_capacity_and_on_demand(store, capacity_restart, None, None)
    }

    pub(crate) fn with_capacity_and_on_demand(
        store: Arc<dyn AgentLifecycleStore>,
        capacity_restart: Arc<OnceLock<Arc<dyn CapacityRecoveryReconnect>>>,
        on_demand: Option<Arc<OnDemandAttachments>>,
        command_wake: Option<tokio::sync::broadcast::Sender<AgentId>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            capacity_restart,
            on_demand,
            command_wake,
        })
    }
}

#[async_trait::async_trait]
impl LiveAgentConnectionLossHandler for DurableAgentConnectionLossHandler {
    async fn connection_lost(&self, attachment: LiveAgentAttachmentIdentity) {
        self.recover(attachment, None).await;
    }

    async fn publication_lost(&self, attachment: LiveAgentAttachmentIdentity, next_fence: u64) {
        self.recover(attachment, Some(next_fence)).await;
    }

    async fn missing_attachment(&self, target: &AgentRuntimeTarget, registry: &LiveAgentRegistry) {
        // The scoped worker rereads the current Agent and fences the receiver.
        // A retry must not repeat the same recovery reads or extend its TTL.
        if self
            .on_demand
            .as_ref()
            .is_some_and(|demand| demand.is_requested(&target.agent_id))
        {
            return;
        }
        let result = self.schedule_missing(target, registry).await;
        if result == MissingRecovery::ReconciliationPending {
            if let Some(on_demand) = &self.on_demand {
                on_demand.request(&target.agent_id);
            }
        }
        tracing::info!(agent_id = %target.agent_id, outcome = ?result,
            "Claimed command attachment recovery decision");
    }

    async fn await_missing_attachment(
        &self,
        target: &AgentRuntimeTarget,
        registry: &LiveAgentRegistry,
        owner: &layer2_core::agent_ownership::OwnershipToken,
    ) {
        let (Some(demand), Some(wake)) = (&self.on_demand, &self.command_wake) else {
            return;
        };
        let mut events = wake.subscribe();
        if self.schedule_missing(target, registry).await != MissingRecovery::ReconciliationPending {
            return;
        }
        demand.request(&target.agent_id);
        let live_target = super::LiveAgentTarget {
            agent_id: target.agent_id.clone(),
            conversation_id: target.conversation_id.clone(),
            runtime_generation: target.runtime_generation,
        };
        // A wake only prompts a recheck. Subscribe before scheduling so an
        // immediately published receiver cannot be missed.
        loop {
            if registry.owned_target_is_recording(&live_target, owner) {
                return;
            }
            match events.recv().await {
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            }
        }
    }
}

impl DurableAgentConnectionLossHandler {
    async fn recover(&self, attachment: LiveAgentAttachmentIdentity, next_fence: Option<u64>) {
        loop {
            let current = match self.store.get_agent(&attachment.agent_id).await {
                Ok(Some(agent)) => agent,
                Ok(None) => return,
                Err(SandboxStoreError::Unavailable(detail)) => {
                    tracing::warn!(
                        agent_id = %attachment.agent_id,
                        %detail,
                        "agent connection recovery read is unavailable"
                    );
                    tokio::time::sleep(RECOVERY_RETRY_DELAY).await;
                    continue;
                }
                Err(error) => {
                    tracing::error!(
                        agent_id = %attachment.agent_id,
                        %error,
                        "agent connection recovery read failed"
                    );
                    return;
                }
            };
            let Some(candidate) = AgentConnectionRecoveryCandidate::from_agent(&current) else {
                return;
            };
            if !reconnect_target_matches(
                (&attachment.conversation_id, attachment.runtime_generation),
                (&candidate.conversation_id, candidate.runtime_generation),
            )
                // A newer lifecycle claim owns recovery once the previously
                // held work completes.
                || !durable_recovery_fence(
                    attachment.authority_fence,
                    current.work.next_fence,
                    next_fence,
                )
            {
                return;
            }
            if let Some(recovery) = self.capacity_restart.get() {
                match recovery.route(&attachment.agent_id).await {
                    Ok(ReconnectAction::Ordinary { expected_revision })
                        if expected_revision == current.revision => {}
                    Ok(ReconnectAction::Ordinary { .. }) => {
                        tokio::task::yield_now().await;
                        continue;
                    }
                    // Failed/unknown attachment outcomes remain durable and
                    // are retried by the restart sweep. Never reopen or replay.
                    Ok(ReconnectAction::Recovered | ReconnectAction::Deferred) => return,
                    Err(RecoveryError::InvalidEvidence) => {
                        tracing::error!(
                            agent_id = %attachment.agent_id,
                            "agent connection recovery refused invalid capacity recovery evidence"
                        );
                        return;
                    }
                    Err(RecoveryError::Unavailable) => {
                        tracing::warn!(
                            agent_id = %attachment.agent_id,
                            "agent connection recovery capacity check unavailable"
                        );
                        return;
                    }
                    Err(error) => {
                        tracing::warn!(
                            agent_id = %attachment.agent_id,
                            %error,
                            "agent connection recovery deferred by capacity recovery"
                        );
                        return;
                    }
                }
            }
            // The scoped connection sweep rediscovers the retained attachment
            // and takes fresh ownership before reconnecting it.
            return;
        }
    }
}

impl LiveAgentRegistry {
    // formal: core — Check the exact current owner after validating the target and the captured channel. | cma_conversation_service::ownership::recording_owner
    pub(super) async fn reconnect_target(
        &self,
        target: &AgentRuntimeTarget,
        writer: Option<&layer3_adapter::ConversationInputSender>,
    ) -> Result<(), AgentRuntimeError> {
        let (identity, owner, source) = {
            let state = self.lock();
            let entry = state
                .entries
                .get(&target.agent_id)
                .ok_or(AgentRuntimeError::NotFound)?;
            if !reconnect_target_matches(
                (&target.conversation_id, target.runtime_generation),
                (&entry.conversation_id, entry.runtime_generation),
            ) {
                return Err(AgentRuntimeError::StaleGeneration);
            }
            let source =
                reconnect_source(writer.map(|writer| entry.input.input.same_channel(writer)))
                    .ok_or(AgentRuntimeError::StaleGeneration)?;
            let identity = LiveAgentAttachmentIdentity {
                agent_id: target.agent_id.clone(),
                conversation_id: target.conversation_id.clone(),
                runtime_generation: target.runtime_generation,
                authority_fence: entry.authority_fence,
                nonce: entry.nonce,
            };
            let owner = entry.manager_authority.clone();
            if owner.as_ref().is_some_and(|owner| {
                let caller = layer2_core::agent_ownership::execution_authority();
                !cma_conversation_service::ownership::authority_is_current(
                    &owner.token,
                    caller.as_deref(),
                )
            }) {
                return Err(AgentRuntimeError::StaleGeneration);
            }
            (identity, owner, source)
        };
        if let Some(owner) = owner {
            owner
                .run(self.end_connection(identity, source))
                .await
                .map_err(|_| AgentRuntimeError::StaleGeneration)?;
        } else {
            self.end_connection(identity, source).await;
        }
        Ok(())
    }

    pub(crate) fn install_connection_loss_handler(
        &self,
        handler: Arc<dyn LiveAgentConnectionLossHandler>,
    ) -> bool {
        self.loss_handler.set(handler).is_ok()
    }

    pub(crate) async fn connection_ended(&self, attachment: LiveAgentAttachmentIdentity) {
        self.end_connection(attachment, ConnectionEnd::Recorder)
            .await;
    }

    async fn end_connection(&self, attachment: LiveAgentAttachmentIdentity, source: ConnectionEnd) {
        let handler = {
            let mut state = self.lock();
            let expected = AttachmentIdentity {
                conversation: &attachment.conversation_id,
                generation: attachment.runtime_generation,
                fence: attachment.authority_fence,
                nonce: attachment.nonce,
            };
            let exact = state.entries.get(&attachment.agent_id).is_some_and(|entry| {
                live_recovery_attachment(
                    expected,
                    entry.recovery_identity(),
                    AttachmentSlot::Published { visible: entry.published },
                )
            });
            if !exact {
                let opening = state.staged.get(&attachment.agent_id).is_some_and(|entry| {
                    live_recovery_attachment(
                        expected,
                        entry.recovery_identity(),
                        AttachmentSlot::Staged { activated: entry.input.activation.is_some() },
                    )
                });
                if retirement_action(false, opening, false, source) == RetirementAction::RemoveStaged
                {
                    super::fence_authority(
                        &mut state,
                        &attachment.agent_id,
                        attachment.runtime_generation,
                        attachment.authority_fence,
                    );
                    state.staged.remove(&attachment.agent_id);
                }
                return;
            }
            let watermark = state.watermarks.get(&attachment.agent_id).map(|watermark| {
                (watermark.runtime_generation, watermark.authority_fence, watermark.fenced)
            });
            let owns_current_authority = live_recovery_watermark(
                attachment.runtime_generation, attachment.authority_fence, watermark,
            );
            let action = retirement_action(true, false, owns_current_authority, source);
            match action {
                RetirementAction::FenceRecorder => {
                    super::authority::fence_lost_recording(&mut state, &attachment);
                }
                RetirementAction::FenceReconnect => {
                    super::fence_authority(
                        &mut state,
                        &attachment.agent_id,
                        attachment.runtime_generation,
                        attachment.authority_fence,
                    );
                }
                RetirementAction::RemovePublished => {}
                RetirementAction::Keep | RetirementAction::RemoveStaged => {
                    unreachable!("published observation always retires the published entry")
                }
            }
            state.entries.remove(&attachment.agent_id);
            matches!(action, RetirementAction::FenceRecorder | RetirementAction::FenceReconnect)
                .then(|| self.loss_handler.get().cloned())
                .flatten()
        };
        if let Some(handler) = handler {
            handler.connection_lost(attachment).await;
        }
    }
}

impl super::LiveAgentAttachment {
    pub(crate) fn identity(&self) -> LiveAgentAttachmentIdentity {
        LiveAgentAttachmentIdentity {
            agent_id: self.agent_id.clone(),
            conversation_id: self.conversation_id.clone(),
            runtime_generation: self.runtime_generation,
            authority_fence: self.authority_fence,
            nonce: self.nonce,
        }
    }
}

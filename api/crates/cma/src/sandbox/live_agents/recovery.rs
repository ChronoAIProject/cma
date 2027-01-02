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

mod missing;
mod retry_wake;
mod selection;
mod wake_rule;

use selection::{reconnect_source, ConnectionEnd};

const RECOVERY_RETRY_DELAY: Duration = Duration::from_secs(1);
const ON_DEMAND_ATTACHMENT_TTL: Duration = Duration::from_secs(120);
const MAX_ON_DEMAND_ATTACHMENTS: usize = 1024;

/// Tracks idle `Ready` Agents that an admitted command or interaction actively
/// needs attached, keeping freshly revived dormant slots unmaterialized until
/// demand arrives.
pub(crate) struct OnDemandAttachments {
    requested: Mutex<HashMap<AgentId, Instant>>,
    wake: Arc<Notify>,
    retained_wakes: Mutex<HashMap<AgentId, retry_wake::RetainedWake>>,
}

impl OnDemandAttachments {
    pub(crate) fn new(wake: Arc<Notify>) -> Self {
        Self {
            requested: Mutex::new(HashMap::new()),
            retained_wakes: Mutex::new(HashMap::new()),
            wake,
        }
    }

    pub(crate) fn request(&self, agent_id: &AgentId) {
        let now = Instant::now();
        let mut requested = self
            .requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if requested.len() >= MAX_ON_DEMAND_ATTACHMENTS {
            requested.retain(|_, until| now < *until);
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
            .is_some_and(|until| now < *until)
    }

    // formal: blocked — The lock cancels any timer chosen by wake_rule::connection_retry_wake before clearing resolved attachment demand. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(crate) fn clear(&self, agent_id: &AgentId) {
        let mut retained = self
            .retained_wakes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        retained.remove(agent_id);
        self.requested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(agent_id);
    }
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
        if result == missing::MissingRecovery::ReconciliationPending {
            if let Some(on_demand) = &self.on_demand {
                on_demand.request(&target.agent_id);
            }
        }
        tracing::info!(agent_id = %target.agent_id, outcome = ?result,
            "Claimed command attachment recovery decision");
    }

    // formal: blocked — Astra, paced settings wait. Subscribe before requesting recovery and recheck the exact owner and usable input after a wake. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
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
        if self.schedule_missing(target, registry).await
            != missing::MissingRecovery::ReconciliationPending
        {
            return;
        }
        demand.request(&target.agent_id);
        // A wake only prompts a recheck. Subscribe before scheduling so an
        // immediately published receiver cannot be missed.
        loop {
            if registry.owned_input_is_usable(target, owner) {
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
            if candidate.conversation_id != attachment.conversation_id
                || candidate.runtime_generation != attachment.runtime_generation
                || current.work.next_fence <= attachment.authority_fence
                // A newer lifecycle claim owns recovery once the previously
                // held work completes.
                || next_fence.is_some_and(|expected| current.work.next_fence != expected)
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
    // formal: blocked — Read channel and owner identity under the registry lock before retiring the exact recording.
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
            if entry.runtime_generation != target.runtime_generation
                || entry.conversation_id != target.conversation_id
            {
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
                layer2_core::agent_ownership::execution_authority()
                    .is_none_or(|caller| owner.token != caller.token || !caller.is_current())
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
            let exact = state
                .entries
                .get(&attachment.agent_id)
                .is_some_and(|entry| exact_attachment(entry, &attachment));
            if !exact {
                let opening = state.staged.get(&attachment.agent_id).is_some_and(|entry| {
                    same_attachment(entry, &attachment) && entry.input.activation.is_none()
                });
                if opening {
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
            let owns_current_authority =
                state
                    .watermarks
                    .get(&attachment.agent_id)
                    .is_some_and(|watermark| {
                        !watermark.fenced
                            && watermark.runtime_generation == attachment.runtime_generation
                            && watermark.authority_fence == attachment.authority_fence
                    });
            if owns_current_authority {
                match source {
                    ConnectionEnd::Recorder => {
                        super::authority::fence_lost_recording(&mut state, &attachment);
                    }
                    ConnectionEnd::ReconnectRequest => {
                        super::fence_authority(
                            &mut state,
                            &attachment.agent_id,
                            attachment.runtime_generation,
                            attachment.authority_fence,
                        );
                    }
                }
            }
            state.entries.remove(&attachment.agent_id);
            owns_current_authority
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

fn exact_attachment(entry: &RegistryEntry, attachment: &LiveAgentAttachmentIdentity) -> bool {
    entry.published && same_attachment(entry, attachment)
}

fn same_attachment(entry: &RegistryEntry, attachment: &LiveAgentAttachmentIdentity) -> bool {
    entry.conversation_id == attachment.conversation_id
        && entry.runtime_generation == attachment.runtime_generation
        && entry.authority_fence == attachment.authority_fence
        && entry.nonce == attachment.nonce
}

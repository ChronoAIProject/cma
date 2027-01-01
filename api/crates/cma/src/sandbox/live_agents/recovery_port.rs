use super::*;
use crate::sandbox::agent_worker::{CapacityRecoveryReconnect, ReconnectAction};
use cma_conversation_service::live_recovery::{self, RetirementState};
use cma_conversation_service::live_recovery_selection::{
    reconnect_target_matches, AttachmentIdentity, ConnectionEnd,
};
use cma_conversation_service::missing_recovery::MissingRecovery;
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::AgentLifecycleStore;

pub(crate) use cma_conversation_service::live_recovery::{
    LiveAgentAttachmentIdentity, OnDemandAttachments,
};

#[path = "recovery/missing_port.rs"]
mod missing;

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
        live_recovery::missing_attachment(&target.agent_id, self.on_demand.as_deref(), || {
            self.schedule_missing(target, registry)
        })
        .await;
    }

    async fn await_missing_attachment(
        &self,
        target: &AgentRuntimeTarget,
        registry: &LiveAgentRegistry,
        owner: &OwnershipToken,
    ) {
        live_recovery::await_missing_attachment(
            &target.agent_id,
            self.on_demand.as_deref(),
            self.command_wake.as_ref(),
            || self.schedule_missing(target, registry),
            || {
                let live_target = LiveAgentTarget {
                    agent_id: target.agent_id.clone(),
                    conversation_id: target.conversation_id.clone(),
                    runtime_generation: target.runtime_generation,
                };
                move || registry.owned_target_is_recording(&live_target, owner)
            },
        )
        .await;
    }
}

impl DurableAgentConnectionLossHandler {
    async fn recover(&self, attachment: LiveAgentAttachmentIdentity, next_fence: Option<u64>) {
        live_recovery::recover(self.store.as_ref(), &attachment, next_fence, || {
            self.ordinary_capacity_revision(&attachment.agent_id)
        })
        .await;
    }

    async fn ordinary_capacity_revision(&self, agent: &AgentId) -> Option<u64> {
        let recovery = self.capacity_restart.get()?;
        match recovery.route(agent).await {
            Ok(ReconnectAction::Ordinary { expected_revision }) => return Some(expected_revision),
            // Failed or unknown attachment outcomes remain durable for the restart sweep.
            Ok(ReconnectAction::Recovered | ReconnectAction::Deferred) => {}
            Err(RecoveryError::InvalidEvidence) => {
                tracing::error!(
                    agent_id = %agent,
                    "agent connection recovery refused invalid capacity recovery evidence"
                );
            }
            Err(RecoveryError::Unavailable) => {
                tracing::warn!(
                    agent_id = %agent,
                    "agent connection recovery capacity check unavailable"
                );
            }
            Err(error) => {
                tracing::warn!(
                    agent_id = %agent,
                    %error,
                    "agent connection recovery deferred by capacity recovery"
                );
            }
        }
        None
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
            let source = live_recovery::reconnect_retained(
                (&target.conversation_id, target.runtime_generation),
                (&entry.conversation_id, entry.runtime_generation),
                || writer.map(|writer| entry.input.input.same_channel(writer)),
            )?;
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
            live_recovery::retire(&mut *state, &attachment, source, || {
                self.loss_handler.get().cloned()
            })
        };
        if let Some(handler) = handler {
            handler.connection_lost(attachment).await;
        }
    }
}

impl RetirementState for RegistryState {
    fn published(&self, agent: &AgentId) -> Option<(AttachmentIdentity<'_>, bool)> {
        self.entries
            .get(agent)
            .map(|entry| (entry.recovery_identity(), entry.published))
    }

    fn staged(&self, agent: &AgentId) -> Option<(AttachmentIdentity<'_>, bool)> {
        self.staged
            .get(agent)
            .map(|entry| (entry.recovery_identity(), entry.input.activation.is_some()))
    }

    fn watermark(&self, agent: &AgentId) -> Option<(u64, u64, bool)> {
        self.watermarks.get(agent).map(|watermark| {
            (
                watermark.runtime_generation,
                watermark.authority_fence,
                watermark.fenced,
            )
        })
    }

    fn fence_recorder(&mut self, attachment: &LiveAgentAttachmentIdentity) {
        super::authority::fence_lost_recording(self, attachment);
    }

    fn fence_authority(&mut self, attachment: &LiveAgentAttachmentIdentity) {
        super::fence_authority(
            self,
            &attachment.agent_id,
            attachment.runtime_generation,
            attachment.authority_fence,
        );
    }

    fn remove_published(&mut self, agent: &AgentId) {
        self.entries.remove(agent);
    }

    fn remove_staged(&mut self, agent: &AgentId) {
        self.staged.remove(agent);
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

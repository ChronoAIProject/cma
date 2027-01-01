use super::*;
use crate::sandbox::agent_worker::{CapacityRecoveryReconnect, ReconnectAction};
use cma_conversation_service::live_recovery;
use cma_conversation_service::missing_recovery::MissingRecovery;
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use layer2_core::sandbox::store::AgentLifecycleStore;

#[path = "recovery/missing_port.rs"]
mod missing;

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
impl LiveAgentConnectionLossHandler<CmaRegistryHost> for DurableAgentConnectionLossHandler {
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

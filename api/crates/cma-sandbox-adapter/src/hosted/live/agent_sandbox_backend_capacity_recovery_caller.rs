use super::{AgentSandboxBackend, ConversationChannel, ConversationUpdate};
use tokio::sync::mpsc;

#[async_trait::async_trait]
impl crate::hosted::live::CapacityRecoveryNativeTransport for AgentSandboxBackend {
    async fn reattach_existing(
        &self,
        request: &cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryRequest,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryResult<(
        ConversationChannel,
        cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryConfirmation,
    )> {
        self.transport
            .reattach_existing_capacity_recovery(request, updates)
            .await
    }
}

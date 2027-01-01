use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{
    AgentConversationStore, AgentMessageSnapshot, Page, PageRequest, ReopenRefusalFence,
    SandboxCheckpointMutation, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
    SandboxStoreError,
};
use layer2_core::sandbox::Agent;

use super::mongo_read_telemetry::Read;
use super::sandbox_mongo::MongoSandboxStore;
mod cleanup;

#[async_trait::async_trait]
impl SandboxLifecycleExecutionStore for MongoSandboxStore {
    async fn retired_runtime_cleanup_plan(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<layer2_core::sandbox::store::RetiredRuntimeCleanupPlan, SandboxStoreError> {
        cleanup::paths(self, sandbox).await
    }

    async fn retired_agent_runtime_paths(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<Vec<layer2_core::sandbox::store::RetiredAgentRuntimePaths>, SandboxStoreError> {
        Ok(cleanup::paths(self, sandbox).await?.agents)
    }

    async fn sandbox_agents(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        self.core()
            .sandbox_agent_page(
                sandbox_id,
                page,
                Read::find,
                |read, cursor| Box::pin(read.next(cursor)),
                super::agents::read_agent,
            )
            .await
    }

    async fn publish_sandbox_checkpoint(
        &self,
        mutation: SandboxCheckpointMutation,
    ) -> Result<(), SandboxStoreError> {
        super::checkpoints::publish_checkpoint(self, mutation).await
    }

    async fn commit_sandbox_lifecycle(
        &self,
        mutation: SandboxLifecycleMutation,
    ) -> Result<(), SandboxStoreError> {
        super::lifecycle_transaction::commit_lifecycle(self, mutation, None).await
    }

    async fn reopen_refusal_snapshot(
        &self,
        id: &layer2_core::AgentId,
    ) -> Result<Option<AgentMessageSnapshot>, SandboxStoreError> {
        self.agent_message_snapshot(id).await
    }

    async fn park_sandbox_reopen_refusal(
        &self,
        mutation: SandboxLifecycleMutation,
        fence: ReopenRefusalFence,
    ) -> Result<(), SandboxStoreError> {
        super::lifecycle_transaction::commit_lifecycle(self, mutation, Some(fence)).await
    }
}

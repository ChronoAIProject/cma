use cma_core_store::lifecycle_execution::agents::{AgentListObservation, SandboxAgentRecords};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{
    AgentConversationStore, AgentMessageSnapshot, Page, PageRequest, ReopenRefusalFence,
    SandboxCheckpointMutation, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
    SandboxStoreError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::Document;

use super::mongo_read_telemetry::Read;
use super::sandbox_mongo::MongoSandboxStore;
mod cleanup;

impl AgentListObservation for Read {
    async fn next_page_row(
        &mut self,
        cursor: &mut mongodb::Cursor<Document>,
    ) -> mongodb::error::Result<Option<Document>> {
        self.next(cursor).await
    }
}

impl SandboxAgentRecords for MongoSandboxStore {
    type Observation = Read;

    fn observe_agents(&self, collection: &str) -> Read {
        Read::find(collection)
    }

    fn decode_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(row)
    }
}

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
        self.core().sandbox_agent_page(self, sandbox_id, page).await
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

use cma_connections::{
    ConnectionAgentFacts, ConnectionError, ConnectionResourceLookup, ConnectionSandboxFacts,
    ConnectionWorkspaceFacts,
};
use layer2_core::{
    sandbox::store::{AgentStore, SandboxStore, WorkspaceStore},
    AgentId, SandboxId, WorkspaceId,
};

use super::profile_services::connection_service_profile;
use crate::store::MongoSandboxStore;

#[async_trait::async_trait]
impl ConnectionResourceLookup for MongoSandboxStore {
    // formal: blocked — MongoSandboxStore supplies the original Sandbox record. Connections connection_target_record_visible owns the lifecycle and owner check. | sandbox_lookup_keeps_exact_owner_lifecycle_and_grants
    async fn sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<ConnectionSandboxFacts>, ConnectionError> {
        Ok(self
            .get_sandbox(id)
            .await
            .map_err(|_| ConnectionError::Unavailable)?
            .map(|sandbox| ConnectionSandboxFacts {
                owner: sandbox.owner,
                status: sandbox.status,
                profile: connection_service_profile(sandbox.profile.content),
                grants: sandbox.credential.effective_reaches(),
            }))
    }

    // formal: blocked — MongoSandboxStore supplies the source Workspace and removal marker. Connections connection_target_record_visible owns the visibility check. | workspace_lookup_checks_owner_and_removal_before_parent_read
    async fn workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<ConnectionWorkspaceFacts>, ConnectionError> {
        Ok(self
            .get_workspace(id)
            .await
            .map_err(|_| ConnectionError::Unavailable)?
            .map(|workspace| ConnectionWorkspaceFacts {
                owner: workspace.owner,
                sandbox: workspace.sandbox_id,
                removed: workspace.removed_at.is_some(),
            }))
    }

    // formal: blocked — MongoSandboxStore supplies the source Agent and canonical status. Connections connection_target_record_visible owns the lifecycle and owner check. | agent_lookup_checks_owner_and_lifecycle_before_parent_read
    async fn agent(&self, id: &AgentId) -> Result<Option<ConnectionAgentFacts>, ConnectionError> {
        Ok(self
            .get_agent(id)
            .await
            .map_err(|_| ConnectionError::Unavailable)?
            .map(|agent| ConnectionAgentFacts {
                owner: agent.owner,
                sandbox: agent.sandbox_id,
                status: agent.status,
            }))
    }
}

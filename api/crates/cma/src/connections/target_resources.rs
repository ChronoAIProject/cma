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
    // formal: blocked — Async Mongo SandboxStore supplies the owner, status and grants for the verified visibility rule.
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

    // formal: blocked — Async Mongo WorkspaceStore supplies the removal marker and owner for the verified visibility rule.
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

    // formal: blocked — Async Mongo AgentStore supplies the lifecycle status and owner for the verified visibility rule.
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

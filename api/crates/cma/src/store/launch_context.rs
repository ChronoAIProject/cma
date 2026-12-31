//! Adapt the Mongo Sandbox model to the Trigger crate's Launch discovery ports.

use cma_trigger::discovery::{AdmissionKeyReader, LaunchContextDiscovery};
use layer2_core::ids::{SandboxProfileId, WorkspaceProfileId};
use layer2_core::sandbox::{Agent, AgentOrigin, Sandbox, Workspace};
use layer2_core::trigger_domain::{Launch, LaunchContextReader, LaunchResolutionError, TriggerId};
use layer2_core::{AgentId, SandboxId, SubjectId};

use super::sandbox_mongo::MongoSandboxStore;

#[async_trait::async_trait]
impl AdmissionKeyReader for MongoSandboxStore {
    async fn read_admission_key(
        &self,
        launch: &Launch,
        origin: &AgentOrigin,
        key: &str,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        cma_trigger::admitted_agent_readback::read_key(
            &self.agent_reuse_bindings,
            &self.agents,
            launch,
            origin,
            key,
            super::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
            super::agents::read_agent,
        )
        .await
    }
}

#[async_trait::async_trait]
impl LaunchContextReader for MongoSandboxStore {
    async fn admitted_trigger_agent(
        &self,
        launch: &Launch,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        LaunchContextDiscovery::new(self, self)
            .admitted_trigger_agent(launch)
            .await
    }
    async fn owned_sandbox(
        &self,
        owner: &SubjectId,
        id: &SandboxId,
    ) -> Result<Option<Sandbox>, LaunchResolutionError> {
        LaunchContextDiscovery::new(self, self)
            .owned_sandbox(owner, id)
            .await
    }
    async fn owned_agent(
        &self,
        owner: &SubjectId,
        agent_id: &AgentId,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        LaunchContextDiscovery::new(self, self)
            .owned_agent(owner, agent_id)
            .await
    }
    async fn newest_matching_sandbox(
        &self,
        owner: &SubjectId,
        profile_id: &SandboxProfileId,
    ) -> Result<Option<Sandbox>, LaunchResolutionError> {
        LaunchContextDiscovery::new(self, self)
            .newest_matching_sandbox(owner, profile_id)
            .await
    }
    async fn matching_workspace(
        &self,
        owner: &SubjectId,
        sandbox_id: &SandboxId,
        profile_id: &WorkspaceProfileId,
    ) -> Result<Option<Workspace>, LaunchResolutionError> {
        LaunchContextDiscovery::new(self, self)
            .matching_workspace(owner, sandbox_id, profile_id)
            .await
    }
    async fn newest_live_trigger_agent(
        &self,
        owner: &SubjectId,
        trigger_id: &TriggerId,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        LaunchContextDiscovery::new(self, self)
            .newest_live_trigger_agent(owner, trigger_id)
            .await
    }
}

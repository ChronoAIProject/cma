use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_types::{AgentId, SandboxId, ServiceId, SubjectId, WorkspaceId};
use layer2_core::profiles::SandboxProfileContent;

use super::ConnectionError;

/// Stored Sandbox authority needed to report connection requirements.
pub struct ConnectionSandboxFacts {
    pub owner: SubjectId,
    pub status: SandboxStatus,
    pub profile: SandboxProfileContent,
    pub grants: Vec<ServiceId>,
}

pub struct ConnectionWorkspaceFacts {
    pub owner: SubjectId,
    pub sandbox: SandboxId,
    pub removed: bool,
}

pub struct ConnectionAgentFacts {
    pub owner: SubjectId,
    pub sandbox: SandboxId,
    pub status: AgentStatus,
}

#[async_trait::async_trait]
pub trait ConnectionResourceLookup: Send + Sync {
    async fn sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<ConnectionSandboxFacts>, ConnectionError>;

    async fn workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<ConnectionWorkspaceFacts>, ConnectionError>;

    async fn agent(&self, id: &AgentId) -> Result<Option<ConnectionAgentFacts>, ConnectionError>;
}

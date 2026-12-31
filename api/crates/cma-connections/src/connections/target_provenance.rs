use cma_sandbox_domain::status::SandboxStatus;
use cma_types::{AgentId, SandboxId, ServiceId, SubjectId};
use layer2_core::profiles::SandboxProfileContent;

use super::ConnectionAgentFacts;
use crate::rules::{ProvenanceReadError, RepositoryBindingObservations};

/// The checked creation owner and retained Agent and Sandbox from one store read.
pub struct ConnectionProvenanceFacts {
    pub person_owner: Option<SubjectId>,
    pub agent: ConnectionAgentFacts,
    pub agent_stopping: bool,
    pub agent_runtime_generation: Option<u64>,
    pub sandbox: ConnectionScopeSandbox,
}

/// The Sandbox facts needed for scope and repository reports.
pub struct ConnectionScopeSandbox {
    pub id: SandboxId,
    pub owner: SubjectId,
    pub status: SandboxStatus,
    pub profile: SandboxProfileContent,
    pub binding: RepositoryBindingObservations,
    pub selection: Option<ConnectionBindingSelection>,
}

pub struct ConnectionBindingSelection {
    pub service: ServiceId,
    pub connection_id: String,
    pub in_scope: bool,
    pub revision: u64,
}

#[async_trait::async_trait]
pub trait ConnectionProvenanceLookup: Send + Sync {
    async fn agent_provenance(
        &self,
        id: &AgentId,
    ) -> Result<ConnectionProvenanceFacts, ProvenanceReadError>;
}

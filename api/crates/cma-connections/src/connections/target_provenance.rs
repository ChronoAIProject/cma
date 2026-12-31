use cma_sandbox_domain::status::SandboxStatus;
use cma_types::{AgentId, SandboxId, ServiceId, SubjectId};

use super::ConnectionAgentFacts;
use crate::rules::{ConnectionCredentialKind, ProvenanceReadError, RepositoryBindingObservations};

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
    pub source: ConnectionCredentialKind,
    pub content: Box<dyn ConnectionScopeContent>,
}

/// Evaluate the admitted scope against the retained Sandbox without another store read.
pub trait ConnectionScopeContent: Send + Sync {
    fn services_for_grants(&self, grants: &[ServiceId]) -> Vec<ServiceId>;

    fn binding_observations(
        &self,
    ) -> (
        RepositoryBindingObservations,
        Option<ConnectionBindingSelection>,
    );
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

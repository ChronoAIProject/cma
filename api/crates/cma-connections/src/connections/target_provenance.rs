use cma_types::{AgentId, SubjectId};
use layer2_core::sandbox::Sandbox;

use super::ConnectionAgentFacts;
use crate::rules::ProvenanceReadError;

/// The checked creation owner and retained Agent and Sandbox from one store read.
pub struct ConnectionProvenanceFacts {
    pub person_owner: Option<SubjectId>,
    pub agent: ConnectionAgentFacts,
    pub agent_stopping: bool,
    pub agent_runtime_generation: Option<u64>,
    pub sandbox: Sandbox,
}

#[async_trait::async_trait]
pub trait ConnectionProvenanceLookup: Send + Sync {
    async fn agent_provenance(
        &self,
        id: &AgentId,
    ) -> Result<ConnectionProvenanceFacts, ProvenanceReadError>;
}

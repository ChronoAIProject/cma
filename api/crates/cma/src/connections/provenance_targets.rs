use cma_connections::{
    ConnectionAgentFacts, ConnectionProvenanceFacts, ConnectionProvenanceLookup,
    ProvenanceReadError,
};
use layer2_core::{
    resource_access::ResourceOwner,
    sandbox::store::{AgentProvenanceStore, SandboxStoreError},
    AgentId,
};

use crate::store::MongoSandboxStore;

#[async_trait::async_trait]
impl ConnectionProvenanceLookup for MongoSandboxStore {
    // formal: blocked — The async Mongo AgentProvenanceStore and Layer 2 creation_provenance provide the retained evidence. Connections provenance_read checks its outcome and creation_owner_matches checks the person owner. | scope_distinguishes_missing_provenance_from_read_failures_before_loading_baseline
    async fn agent_provenance(
        &self,
        id: &AgentId,
    ) -> Result<ConnectionProvenanceFacts, ProvenanceReadError> {
        let snapshot = self
            .agent_provenance_snapshot(id)
            .await
            .map_err(observe_store_error)?;
        let creation = snapshot
            .creation_provenance(id)
            .map_err(|_| ProvenanceReadError::InvalidCreation)?;
        let person_owner = match creation.owner {
            ResourceOwner::Person { subject } => Some(subject),
            _ => None,
        };
        let lineage = snapshot.resource.lineage;
        let agent = lineage.agent.ok_or(ProvenanceReadError::Missing)?;
        Ok(ConnectionProvenanceFacts {
            person_owner,
            agent: ConnectionAgentFacts {
                owner: agent.owner,
                sandbox: agent.sandbox_id,
                status: agent.status,
            },
            agent_stopping: agent.requested_stop_reason.is_some(),
            agent_runtime_generation: agent.conversation.runtime_generation,
            sandbox: lineage.sandbox,
        })
    }
}

// formal: blocked — The Layer 2 SandboxStoreError variants supply the store's exact absence observation. Connections provenance_read checks the public result. | provenance_reader_distinguishes_store_absence_from_store_failures
fn observe_store_error(error: SandboxStoreError) -> ProvenanceReadError {
    match error {
        SandboxStoreError::NotFound => ProvenanceReadError::Missing,
        _ => ProvenanceReadError::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::{observe_store_error, ProvenanceReadError, SandboxStoreError};

    #[test]
    fn provenance_reader_distinguishes_store_absence_from_store_failures() {
        assert_eq!(
            observe_store_error(SandboxStoreError::NotFound),
            ProvenanceReadError::Missing
        );
        for failure in [
            SandboxStoreError::Unavailable("store failure".into()),
            SandboxStoreError::Corrupt("wrong lineage".into()),
        ] {
            assert_eq!(
                observe_store_error(failure),
                ProvenanceReadError::Unavailable
            );
        }
    }
}

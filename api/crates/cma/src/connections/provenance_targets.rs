use cma_connections::{
    ConnectionAgentFacts, ConnectionBindingSelection, ConnectionCredentialKind,
    ConnectionProvenanceFacts, ConnectionProvenanceLookup, ConnectionScopeContent,
    ConnectionScopeSandbox, ProvenanceReadError, RepositoryBindingObservations,
};
use layer2_core::{
    resource_access::ResourceOwner,
    sandbox::{
        store::{AgentProvenanceStore, SandboxStoreError},
        Sandbox, SandboxCredentialSource,
    },
    AgentId, ServiceId,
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
            sandbox: ConnectionScopeSandbox {
                id: lineage.sandbox.id.clone(),
                owner: lineage.sandbox.owner.clone(),
                status: lineage.sandbox.status,
                source: credential_kind(&lineage.sandbox.credential.source),
                content: Box::new(SandboxScopeContent(lineage.sandbox)),
            },
        })
    }
}

struct SandboxScopeContent(Sandbox);

impl ConnectionScopeContent for SandboxScopeContent {
    // formal: no decision — Pass the admitted service IDs to the original profile model.
    fn services_for_grants(&self, grants: &[ServiceId]) -> Vec<ServiceId> {
        self.0
            .profile
            .content
            .connection_services_for_grants(grants)
    }

    // formal: blocked — Layer 2 RuntimeBinding equality and Sandbox validators supply model facts. Connections observed_repository_binding decides eligibility, delivery and rotation. | binding_requires_delivery_for_the_current_scope_generation
    fn binding_observations(
        &self,
    ) -> (
        RepositoryBindingObservations,
        Option<ConnectionBindingSelection>,
    ) {
        let sandbox = &self.0;
        let credential = &sandbox.credential;
        let runtime = sandbox.runtime.as_ref();
        let scope = credential.service_scope.as_ref();
        let binding = RepositoryBindingObservations {
            runtime_generation: runtime.and_then(|runtime| runtime.provision_generation),
            scope_runtime_matches: runtime
                .zip(scope)
                .map(|(runtime, scope)| scope.runtime == *runtime),
            operation_in_flight: sandbox.in_flight_operation().is_some(),
            sandbox_valid: sandbox.validate().is_ok(),
            credential_valid: credential.validate(),
            delivered: credential.delivered,
            pending: credential.pending.is_some(),
            current_generation: credential
                .current
                .as_ref()
                .map(|current| current.generation),
            generation_floor: credential.service_access_generation_floor(),
            key_generation: credential.key_generation,
        };
        let selection =
            credential
                .selected_connection()
                .map(|selection| ConnectionBindingSelection {
                    service: selection.service.clone(),
                    connection_id: selection.connection_id.clone(),
                    in_scope: selection.matches_scope(&credential.effective_reaches()),
                    revision: scope.map_or(0, |scope| scope.revision),
                });
        (binding, selection)
    }
}

// formal: no decision — Carry the observed source variant without interpreting its payload.
pub(super) fn credential_kind(source: &SandboxCredentialSource) -> ConnectionCredentialKind {
    match source {
        SandboxCredentialSource::Managed => ConnectionCredentialKind::Managed,
        SandboxCredentialSource::ManagedConnection { .. } => {
            ConnectionCredentialKind::ManagedConnection
        }
        SandboxCredentialSource::Provided { .. } => ConnectionCredentialKind::Provided,
        SandboxCredentialSource::Binding { .. } => ConnectionCredentialKind::Binding,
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

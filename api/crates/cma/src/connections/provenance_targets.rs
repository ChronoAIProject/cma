use cma_connections::{
    ConnectionAgentFacts, ConnectionBindingSelection, ConnectionProvenanceFacts,
    ConnectionProvenanceLookup, ConnectionScopeSandbox, ProvenanceReadError,
    RepositoryBindingObservations,
};
use layer2_core::{
    resource_access::ResourceOwner,
    sandbox::{
        store::{AgentProvenanceStore, SandboxStoreError},
        Sandbox,
    },
    AgentId,
};

use super::profile_services::connection_service_profile;
use crate::store::MongoSandboxStore;

#[async_trait::async_trait]
impl ConnectionProvenanceLookup for MongoSandboxStore {
    // formal: blocked — Async Mongo AgentProvenanceStore and Layer 2 creation_provenance provide
    // the validated creation owner and lineage for the verified read result and scope decisions.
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
            .map_err(|_| ProvenanceReadError::Missing)?;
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
            sandbox: observe_sandbox(lineage.sandbox),
        })
    }
}

// formal: blocked — Layer 2 model validators and RuntimeBinding equality provide observations to the verified scope and repository binding rules.
fn observe_sandbox(sandbox: Sandbox) -> ConnectionScopeSandbox {
    let credential = &sandbox.credential;
    let runtime = sandbox.runtime.as_ref();
    let scope = credential.service_scope.as_ref();
    let binding = RepositoryBindingObservations {
        runtime_generation: runtime.and_then(|runtime| runtime.provision_generation),
        scope_runtime_matches: runtime
            .zip(scope)
            .map(|(runtime, scope)| &scope.runtime == runtime),
        operation_in_flight: sandbox.in_flight_operation().is_some(),
        sandbox_valid: sandbox.validate().is_ok(),
        managed: credential.source.is_managed(),
        credential_valid: credential.validate(),
        delivered: credential.delivered,
        pending: credential.pending.is_some(),
        current_generation: credential
            .current
            .as_ref()
            .map(|current| current.generation),
        generation_floor: credential.service_access_generation_floor(),
        key_generation: credential.key_generation,
        rotation_needed: sandbox.needs_service_access_credential(),
    };
    let selection = credential
        .selected_connection()
        .map(|selection| ConnectionBindingSelection {
            service: selection.service.clone(),
            connection_id: selection.connection_id.clone(),
            in_scope: selection.matches_scope(&credential.effective_reaches()),
            revision: scope.map_or(0, |scope| scope.revision),
        });
    ConnectionScopeSandbox {
        id: sandbox.id,
        owner: sandbox.owner,
        status: sandbox.status,
        profile: connection_service_profile(sandbox.profile.content),
        binding,
        selection,
    }
}

// formal: blocked — Layer 2 SandboxStoreError supplies the read observation for the verified
// provenance_read result. Evidence validation stays on the original snapshot.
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

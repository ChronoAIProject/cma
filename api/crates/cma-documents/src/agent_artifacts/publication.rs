use std::{sync::Arc, time::Duration};

use crate::agent_artifact_authority::{
    artifact_publication_fence_matches, artifact_publication_scope_matches,
    check_artifact_publication_deadline, check_artifact_publication_snapshot,
    observed_artifact_scope, ArtifactAuthorityError,
};
use crate::agent_artifact_policy::replay_observed_artifact;

use super::{
    ArtifactAccess, ArtifactBinding, ArtifactSnapshot, ArtifactStoreFailure, StoredAgentArtifact,
};
use cma_types::resource_access::{AccessError, ResourceCapability, ResourceTarget};

/// Opaque live authority created only by the publication service. Persisted
/// audit cannot be reconstructed into this proof or renew its deadline.
pub struct ArtifactPublication<A: ArtifactAccess> {
    pub(super) access: Arc<A>,
    pub(super) authorized: A::Authority,
    pub(super) record: StoredAgentArtifact<A::Audit>,
    pub(super) deadline: tokio::time::Instant,
}
impl<A: ArtifactAccess> ArtifactPublication<A> {
    pub(super) const LIFETIME: Duration = Duration::from_secs(15);
    // formal: no decision — Borrow the requested record.
    pub fn record(&self) -> &StoredAgentArtifact<A::Audit> {
        &self.record
    }
    // formal: no decision — Construct the Agent target from the bound Agent ID.
    pub fn target(&self) -> ResourceTarget {
        ResourceTarget::Agent {
            agent_id: self.record.binding.agent_id.clone(),
        }
    }
    // formal: blocked — tokio::time::Instant orders the clock reading against the deadline. check_artifact_publication_deadline gives expiry precedence over the capability observation. | agent_artifact_service_boundary::artifact_service_preserves_publication_and_read_authority
    pub fn require_current(&self) -> Result<(), A::Error> {
        check_artifact_publication_deadline(tokio::time::Instant::now().cmp(&self.deadline), || {
            self.access
                .require(&self.authorized, ResourceCapability::ManageSharing)
        })
        .map_err(|error| match error {
            ArtifactAuthorityError::Observation(error) => error.into(),
            ArtifactAuthorityError::Rejected => AccessError::RevalidationRequired.into(),
        })
    }
    // formal: blocked — The host supplies the fence and scope, and serde_json and SHA-256 encode the Worktree identity. check_artifact_publication_snapshot preserves refusal order and the three comparators check the observed fence, binding and scope. | agent_artifact_service_boundary::artifact_service_preserves_publication_and_read_authority
    pub fn validate_snapshot(&self, snapshot: &A::Snapshot) -> Result<(), A::Error> {
        self.require_current()?;
        let observed = snapshot.fence();
        let authorized = self.access.snapshot(&self.authorized).fence();
        check_artifact_publication_snapshot(
            artifact_publication_fence_matches(
                A::Snapshot::fence_fields(&observed),
                A::Snapshot::fence_fields(&authorized),
            ),
            || Ok(ArtifactBinding::from_snapshot(snapshot)?.matches(&self.record.binding)),
            || {
                let observed = snapshot.scope(&self.target())?;
                let authorized = self.access.snapshot(&self.authorized).scope(&self.target())?;
                Ok(artifact_publication_scope_matches(
                    observed_artifact_scope(&observed),
                    observed_artifact_scope(&authorized),
                ))
            },
        )
        .map_err(|error: ArtifactAuthorityError<A::StoreError>| match error {
            ArtifactAuthorityError::Observation(error) => error.into(),
            ArtifactAuthorityError::Rejected => {
                A::StoreError::from(ArtifactStoreFailure::Conflict).into()
            }
        })
    }
    // formal: blocked — tokio::time::Instant and ArtifactAccess::require gate retained bytes. replay_observed_artifact compares both complete observations. | agent_artifact_service_boundary::artifact_service_preserves_publication_and_read_authority
    pub fn replay(
        &self,
        record: StoredAgentArtifact<A::Audit>,
    ) -> Result<StoredAgentArtifact<A::Audit>, A::Error> {
        self.require_current()?;
        record.content()?;
        replay_observed_artifact(record.replay_observation(), self.record.replay_observation())
            .map_err(|_| A::StoreError::from(ArtifactStoreFailure::IdempotencyConflict))?;
        Ok(record)
    }
}

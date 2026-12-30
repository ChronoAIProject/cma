use std::{sync::Arc, time::Duration};

use crate::agent_artifact_authority::{
    check_artifact_publication_snapshot, check_artifact_publication_window, ArtifactAuthorityError,
};
use crate::agent_artifact_policy::{validate_artifact_replay, ArtifactReplayFields};

use super::{
    ArtifactAccess, ArtifactAudit, ArtifactBinding, ArtifactSnapshot, ArtifactStoreFailure,
    StoredAgentArtifact,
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
    pub fn record(&self) -> &StoredAgentArtifact<A::Audit> {
        &self.record
    }
    pub fn target(&self) -> ResourceTarget {
        ResourceTarget::Agent {
            agent_id: self.record.binding.agent_id.clone(),
        }
    }
    // formal: blocked — tokio::time::Instant and AccessDecision::require supply the deadline and capability observations. Documents gives expiry precedence and passes through the capability error.
    pub fn require_current(&self) -> Result<(), A::Error> {
        check_artifact_publication_window(tokio::time::Instant::now() >= self.deadline, || {
            self.access
                .require(&self.authorized, ResourceCapability::ManageSharing)
        })
        .map_err(|error| match error {
            ArtifactAuthorityError::Observation(error) => error.into(),
            ArtifactAuthorityError::Rejected => AccessError::RevalidationRequired.into(),
        })
    }
    // formal: blocked — ArtifactBinding::from_snapshot uses serde and SHA-256, and ResourceAccessSnapshot::scope evaluates the access snapshot. Documents orders the comparisons and stops at the first refusal.
    pub fn validate_snapshot(&self, snapshot: &A::Snapshot) -> Result<(), A::Error> {
        self.require_current()?;
        check_artifact_publication_snapshot(
            snapshot.fence() == self.access.snapshot(&self.authorized).fence(),
            || Ok(ArtifactBinding::from_snapshot(snapshot)? == self.record.binding),
            || {
                Ok(snapshot.scope(&self.target())?
                    == self
                        .access
                        .snapshot(&self.authorized)
                        .scope(&self.target())?)
            },
        )
        .map_err(|error: ArtifactAuthorityError<A::StoreError>| match error {
            ArtifactAuthorityError::Observation(error) => error.into(),
            ArtifactAuthorityError::Rejected => {
                A::StoreError::from(ArtifactStoreFailure::Conflict).into()
            }
        })
    }
    // formal: blocked — tokio::time::Instant and AccessDecision::require gate retained bytes. The proved replay rule then checks the requested and stored identities.
    pub fn replay(
        &self,
        record: StoredAgentArtifact<A::Audit>,
    ) -> Result<StoredAgentArtifact<A::Audit>, A::Error> {
        self.require_current()?;
        record.content()?;
        validate_artifact_replay(
            ArtifactReplayFields {
                id: &record.metadata.id,
                name: &record.metadata.name,
                media_type: &record.metadata.media_type,
                content_base64: &record.content_base64,
            },
            ArtifactReplayFields {
                id: &self.record.metadata.id,
                name: &self.record.metadata.name,
                media_type: &self.record.metadata.media_type,
                content_base64: &self.record.content_base64,
            },
            record.binding == self.record.binding,
            record.authorization.fields().actor == self.record.authorization.fields().actor,
        )
        .map_err(|_| A::StoreError::from(ArtifactStoreFailure::IdempotencyConflict))?;
        Ok(record)
    }
}

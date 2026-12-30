use std::time::Duration;

use cma_documents::agent_artifact_authority::{
    check_artifact_publication_snapshot, check_artifact_publication_window, ArtifactAuthorityError,
};
use cma_documents::agent_artifact_policy::{validate_artifact_replay, ArtifactReplayFields};

use super::{ArtifactBinding, StoredAgentArtifact};
use crate::resource_access::{
    AccessError, AuthorizedResource, ResourceAccessError, ResourceAccessSnapshot,
    ResourceAccessStoreError, ResourceCapability, ResourceTarget,
};

/// Opaque live authority created only by the publication service. Persisted
/// audit cannot be reconstructed into this proof or renew its deadline.
pub struct ArtifactPublication {
    pub(super) authorized: AuthorizedResource,
    pub(super) record: StoredAgentArtifact,
    pub(super) deadline: tokio::time::Instant,
}
impl ArtifactPublication {
    pub(super) const LIFETIME: Duration = Duration::from_secs(15);
    pub fn record(&self) -> &StoredAgentArtifact {
        &self.record
    }
    pub fn target(&self) -> ResourceTarget {
        ResourceTarget::Agent {
            agent_id: self.record.binding.agent_id.clone(),
        }
    }
    // formal: blocked — tokio::time::Instant and AccessDecision::require supply the deadline and capability observations. Documents gives expiry precedence and passes through the capability error.
    pub fn require_current(&self) -> Result<(), ResourceAccessError> {
        check_artifact_publication_window(tokio::time::Instant::now() >= self.deadline, || {
            self.authorized
                .decision
                .require(ResourceCapability::ManageSharing)
        })
        .map_err(|error| match error {
            ArtifactAuthorityError::Observation(error) => error.into(),
            ArtifactAuthorityError::Rejected => AccessError::RevalidationRequired.into(),
        })
    }
    // formal: blocked — ArtifactBinding::from_snapshot uses serde and SHA-256, and ResourceAccessSnapshot::scope evaluates the access snapshot. Documents orders the comparisons and stops at the first refusal.
    pub fn validate_snapshot(
        &self,
        snapshot: &ResourceAccessSnapshot,
    ) -> Result<(), ResourceAccessError> {
        self.require_current()?;
        check_artifact_publication_snapshot(
            snapshot.fence() == self.authorized.snapshot.fence(),
            || Ok(ArtifactBinding::from_snapshot(snapshot)? == self.record.binding),
            || {
                Ok(snapshot.scope(&self.target())?
                    == self.authorized.snapshot.scope(&self.target())?)
            },
        )
        .map_err(
            |error: ArtifactAuthorityError<ResourceAccessStoreError>| match error {
                ArtifactAuthorityError::Observation(error) => error.into(),
                ArtifactAuthorityError::Rejected => ResourceAccessStoreError::Conflict.into(),
            },
        )
    }
    // formal: blocked — tokio::time::Instant and AccessDecision::require gate retained bytes. The proved replay rule then checks the requested and stored identities.
    pub fn replay(
        &self,
        record: StoredAgentArtifact,
    ) -> Result<StoredAgentArtifact, ResourceAccessError> {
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
            record.authorization.actor == self.record.authorization.actor,
        )
        .map_err(|_| ResourceAccessStoreError::IdempotencyConflict)?;
        Ok(record)
    }
}

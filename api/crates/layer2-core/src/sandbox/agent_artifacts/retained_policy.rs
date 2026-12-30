//! Replay and read-selection rules for retained Agent artifacts.

use super::StoredAgentArtifact;
use crate::resource_access::ResourceAccessStoreError;

pub(super) fn validate_artifact_replay(
    record: &StoredAgentArtifact,
    requested: &StoredAgentArtifact,
) -> Result<(), ResourceAccessStoreError> {
    if record.binding != requested.binding
        || record.metadata.id != requested.metadata.id
        || record.metadata.name != requested.metadata.name
        || record.metadata.media_type != requested.metadata.media_type
        || record.content_base64 != requested.content_base64
        || record.authorization.actor != requested.authorization.actor
    {
        return Err(ResourceAccessStoreError::IdempotencyConflict);
    }
    Ok(())
}

pub(super) fn validate_artifact_lookup(
    actual_id: &str,
    requested_id: &str,
    same_binding: bool,
) -> Result<(), ResourceAccessStoreError> {
    if !same_binding || actual_id != requested_id {
        return Err(ResourceAccessStoreError::Corrupt);
    }
    Ok(())
}

pub(super) fn validate_artifact_page_row(
    id: &str,
    previous: Option<&str>,
    same_binding: bool,
) -> Result<(), ResourceAccessStoreError> {
    if !same_binding || previous.is_some_and(|prior| id <= prior) {
        return Err(ResourceAccessStoreError::Corrupt);
    }
    Ok(())
}

//! Replay and read-selection rules for retained Agent artifacts.

use crate::document_artifacts::DocumentError;
use crate::rules::after_cursor;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_policy_spec.rs");

/// The retained request fields that must agree on an idempotent replay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactReplayFields<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub media_type: &'a str,
    pub content_base64: &'a str,
}

/// Rule — Replay requires the same binding, actor, artifact ID, name, media type and canonical payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_replay_result(retained, requested, same_binding, same_actor, result)))]
pub fn validate_artifact_replay(
    retained: ArtifactReplayFields<'_>,
    requested: ArtifactReplayFields<'_>,
    same_binding: bool,
    same_actor: bool,
) -> Result<(), DocumentError> {
    if !same_binding
        || retained.id != requested.id
        || retained.name != requested.name
        || retained.media_type != requested.media_type
        || retained.content_base64 != requested.content_base64
        || !same_actor
    {
        return Err(DocumentError::IdempotencyConflict);
    }
    Ok(())
}

/// Rule — A point lookup must return the exact requested artifact under the selected binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_lookup_result(actual_id, requested_id, same_binding, result)))]
pub fn validate_artifact_lookup(
    actual_id: &str,
    requested_id: &str,
    same_binding: bool,
) -> Result<(), DocumentError> {
    if !same_binding || actual_id != requested_id {
        return Err(DocumentError::Corrupt);
    }
    Ok(())
}

/// Rule — Every row, including lookahead, belongs to the selected binding and is strictly after its predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_page_row_result(id, previous, same_binding, result)))]
pub fn validate_artifact_page_row(
    id: &str,
    previous: Option<&str>,
    same_binding: bool,
) -> Result<(), DocumentError> {
    if !same_binding {
        return Err(DocumentError::Corrupt);
    }
    if let Some(previous) = previous {
        if !after_cursor(id.as_bytes(), previous.as_bytes()) {
            return Err(DocumentError::Corrupt);
        }
    }
    Ok(())
}

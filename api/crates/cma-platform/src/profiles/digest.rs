use serde::Serialize;

use super::ProfileError;

/// SHA-256 of canonical JSON with recursively sorted keys and no whitespace.
// Open proof — Bind the Serde result to the typed profile error and the SHA-256 result to canonical content.
pub fn content_digest<T: Serialize>(content: &T) -> Result<String, ProfileError> {
    cma_types::content_digest(content)
        .map_err(|_| ProfileError::new("content_not_serializable", "content"))
}

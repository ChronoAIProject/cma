use serde::Serialize;

use super::ProfileError;

/// SHA-256 of canonical JSON with recursively sorted keys and no whitespace.
// formal: open — Prove the profile error mapping around the Serde JSON digest adapter.
pub fn content_digest<T: Serialize>(content: &T) -> Result<String, ProfileError> {
    cma_types::content_digest(content)
        .map_err(|_| ProfileError::new("content_not_serializable", "content"))
}

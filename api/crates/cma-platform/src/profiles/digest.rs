use serde::Serialize;

use super::ProfileError;

/// SHA-256 of canonical JSON with recursively sorted keys and no whitespace.
// formal: blocked — Adapt the canonical JSON serialization error to the profile contract. | profile_digest_preserves_canonical_content_and_serialization_errors
pub fn content_digest<T: Serialize>(content: &T) -> Result<String, ProfileError> {
    cma_types::content_digest(content)
        .map_err(|_| ProfileError::new("content_not_serializable", "content"))
}

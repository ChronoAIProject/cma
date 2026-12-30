use serde::Serialize;

use super::ProfileError;

/// Adapt the common canonical content digest to the profile error surface.
// formal: core — Preserve the canonical content digest and map its serialization refusal. | cma_types::content_digest
pub fn content_digest<T: Serialize>(content: &T) -> Result<String, ProfileError> {
    cma_types::content_digest(content)
        .map_err(|_| ProfileError::new("content_not_serializable", "content"))
}

//! Admission rules for new Agent artifact publications.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_artifact_admission_spec.rs");

/// Maximum number of retained artifact records per Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_AGENT_ARTIFACTS: usize = 256;

/// Rule — A publication key uses one to 255 bytes and excludes ASCII controls.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_publication_key_result(key@, result)))]
pub fn valid_artifact_publication_key(key: &[u8]) -> bool {
    if key.is_empty() || key.len() > 255 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= key.len(), 1 <= key.len() <= 255, artifact_key_prefix(key@, index as int),
        decreases key.len() - index
    ))]
    while index < key.len() {
        let byte = key[index];
        if byte < 32 || byte == 127 {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — A new artifact fits only when the retained count is below capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures artifact_capacity_result(count, result)))]
pub fn has_artifact_capacity(count: u64) -> bool {
    count < MAX_AGENT_ARTIFACTS as u64
}

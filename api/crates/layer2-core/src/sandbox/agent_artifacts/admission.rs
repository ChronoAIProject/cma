//! Admission rules for new Agent artifact publications.

pub const MAX_AGENT_ARTIFACTS: usize = 256;

pub(super) fn valid_artifact_publication_key(key: &str) -> bool {
    !(key.is_empty() || key.len() > 255 || key.bytes().any(|b| b.is_ascii_control()))
}

pub fn has_artifact_capacity(count: u64) -> bool {
    count < MAX_AGENT_ARTIFACTS as u64
}

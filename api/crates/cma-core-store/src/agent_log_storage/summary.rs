//! Validated extent and optional semantic checkpoint of a legacy Agent log.

use super::INTEGRITY_HASH_BYTES;
use layer2_core::sandbox::AgentLogCheckpoint;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct LogSummary {
    pub entry_count: u64,
    pub encoded_bytes: usize,
    pub head_hash: [u8; INTEGRITY_HASH_BYTES],
    pub semantic: Option<AgentLogCheckpoint>,
}

impl LogSummary {
    // formal: no decision — Return the validated entry count.
    pub const fn entry_count(&self) -> u64 {
        self.entry_count
    }

    // formal: no decision — Return the same stored checkpoint by reference.
    pub fn semantic(&self) -> Option<&AgentLogCheckpoint> {
        self.semantic.as_ref()
    }

    // formal: no decision — Attach the supplied checkpoint to the original summary.
    pub fn with_semantic(mut self, semantic: AgentLogCheckpoint) -> Self {
        self.semantic = Some(semantic);
        self
    }
}

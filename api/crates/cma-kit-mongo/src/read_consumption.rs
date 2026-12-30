//! Counters for BSON consumed by one find traversal.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_consumption_spec.rs");

/// A traversal starts incomplete and retains any rows consumed before its end.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default)]
pub struct ReadConsumption {
    pub documents: u64,
    pub bytes: u64,
    pub completed: bool,
}

/// The increments published for a finished traversal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ReadDeltas {
    pub operations: u64,
    pub failures: u64,
    pub documents: u64,
    pub bytes: u64,
}

impl ReadConsumption {
    /// Rule — Count one raw row and its encoded bytes, saturating the two counters independently.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        read_document_rule(*old(self), *final(self), encoded_bytes)
    ))]
    pub fn document(&mut self, encoded_bytes: u64) {
        self.documents = self.documents.saturating_add(1);
        self.bytes = self.bytes.saturating_add(encoded_bytes);
    }

    /// Rule — Mark the traversal successful and preserve its consumed counters.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        read_complete_rule(*old(self), *final(self))
    ))]
    pub fn complete(&mut self) {
        self.completed = true;
    }

    /// Rule — Publish exactly one operation, a failure when incomplete, and the full consumed counts.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_deltas_rule(*self, result)))]
    pub fn deltas(&self) -> ReadDeltas {
        ReadDeltas {
            operations: 1,
            failures: if self.completed { 0 } else { 1 },
            documents: self.documents,
            bytes: self.bytes,
        }
    }
}

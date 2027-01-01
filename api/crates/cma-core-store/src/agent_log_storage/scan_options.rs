use crate::agent_log_segments::{
    writer_plan::PHYSICAL_AGENT_LOG_ENTRIES, DELETE_RESERVE_BYTES, NORMAL_AGENT_LOG_BYTES,
    STOP_RESERVE_BYTES,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scan_options_spec.rs");

pub const PHYSICAL_AGENT_LOG_BYTES: usize =
    NORMAL_AGENT_LOG_BYTES + STOP_RESERVE_BYTES + DELETE_RESERVE_BYTES;

/// The entire bounded range plus an unexpected row fits in a single count
/// window. MongoDB still splits large responses at its wire byte limit.
pub const COMPLETE_SCAN_BATCH: u32 = (PHYSICAL_AGENT_LOG_ENTRIES + 1) as u32;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ScanOptions {
    pub snapshot: bool,
    pub raw_batches: bool,
    pub limits: (u64, usize),
}

impl ScanOptions {
    // formal: no decision — Use the physical limits and preserve the caller's cursor and snapshot modes.
    pub fn new(snapshot: bool, raw_batches: bool) -> Self {
        Self {
            snapshot,
            raw_batches,
            limits: (PHYSICAL_AGENT_LOG_ENTRIES, PHYSICAL_AGENT_LOG_BYTES),
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_scan_limit_intersection(
        self, max_entries, max_bytes, result,
    )))]
    pub fn with_limits(mut self, max_entries: u64, max_bytes: usize) -> Self {
        self.limits = (self.limits.0.min(max_entries), self.limits.1.min(max_bytes));
        self
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum CursorMode {
    OwnedDocument,
    BorrowedBatch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures legacy_scan_cursor_mode(raw_batches, mode)))]
pub fn cursor_mode(raw_batches: bool) -> CursorMode {
    if raw_batches {
        CursorMode::BorrowedBatch
    } else {
        CursorMode::OwnedDocument
    }
}

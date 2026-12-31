//! Select the original recovery publication and retained log reads.

use super::result_rules::ResultPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_read_spec.rs");

/// The first work revision reuses admission. Later records use their own numbered publication.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures recovery_receipt_step_rule(revision, step)))]
pub fn recovery_receipt_step(revision: u64) -> Option<u64> {
    if revision == 1 {
        None
    } else {
        Some(revision)
    }
}

/// Completed work must verify exactly its stored status event.
#[cfg_attr(verus_keep_ghost, verus_spec(point => ensures recovery_receipt_event_rule(phase, through, point)))]
pub fn recovery_receipt_event(phase: ResultPhase, through: u64) -> Option<u64> {
    if matches!(phase, ResultPhase::Completed) {
        Some(through)
    } else {
        None
    }
}

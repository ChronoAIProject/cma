//! Authorization to use the legacy provenance scan, and its continuation rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provenance_backfill_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DurableProgress {
    Advanced,
    Busy,
    SweepFinished,
    Inactive,
    Deferred,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackfillAction {
    LegacyScan,
    Durable { wait_seconds: u64 },
    LostActivation,
    Deferred,
    Unavailable,
}

// Rule — Only an inactive durable observation before first activation permits a legacy scan. A recorded durable step returns its exact retry delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provenance_durable_rule(activated, progress, result)))]
pub fn provenance_durable(activated: bool, progress: DurableProgress) -> BackfillAction {
    match progress {
        DurableProgress::Advanced => BackfillAction::Durable { wait_seconds: 0 },
        DurableProgress::Busy => BackfillAction::Durable { wait_seconds: 5 },
        DurableProgress::SweepFinished => BackfillAction::Durable { wait_seconds: 300 },
        DurableProgress::Inactive if !activated => BackfillAction::LegacyScan,
        DurableProgress::Inactive => BackfillAction::LostActivation,
        DurableProgress::Deferred => BackfillAction::Deferred,
        DurableProgress::Unavailable => BackfillAction::Unavailable,
    }
}

// Rule — The common prefix is exactly the equal leading bytes ending at the first mismatch or the end of either cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provenance_cursor_prefix_rule(previous, next, result)))]
pub fn provenance_cursor_prefix(previous: &[u8], next: &[u8]) -> usize {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= previous.len(),
        index <= next.len(),
        forall|j: int| 0 <= j < index ==> previous@[j] == next@[j],
        decreases previous.len() - index,
    ))]
    while index < previous.len() && index < next.len() && previous[index] == next[index] {
        index += 1;
    }
    index
}

// Rule — A cursor advances at the first differing byte, or from a proper prefix to a longer cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provenance_cursor_order_rule(previous, next, result)))]
pub fn provenance_cursor_advances(previous: &[u8], next: &[u8]) -> bool {
    let index = provenance_cursor_prefix(previous, next);
    if index < previous.len() && index < next.len() {
        previous[index] < next[index]
    } else {
        previous.len() < next.len()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorAction {
    Advance,
    Retry,
    Restart,
}

// Rule — Resume only at the last returned row and beyond the previous cursor. Exhaustion restarts the sweep.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provenance_page_rule(previous, next, last, result)))]
pub fn provenance_page(
    previous: Option<&[u8]>,
    next: Option<&[u8]>,
    last: Option<&[u8]>,
) -> CursorAction {
    let Some(next) = next else {
        return CursorAction::Restart;
    };
    let advances = match previous {
        None => true,
        Some(previous) => provenance_cursor_advances(previous, next),
    };
    match last {
        Some(last)
            if advances && next.len() == last.len() && crate::rules::byte_prefix(next, last) =>
        {
            CursorAction::Advance
        }
        _ => CursorAction::Retry,
    }
}

// Rule — Deferred work contributes no result. Record exactly one write or one refusal when reported.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provenance_item_rule(outcome, result)))]
pub fn provenance_item(outcome: Result<Option<bool>, ()>) -> Option<(u16, u16)> {
    match outcome {
        Ok(None) => None,
        Ok(Some(true)) => Some((1, 0)),
        Ok(Some(false)) => Some((0, 0)),
        Err(()) => Some((0, 1)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ProvenanceWorkerTiming {
    pub startup_delay_seconds: u64,
    pub io_timeout_seconds: u64,
    pub scan_delay_millis: u64,
    pub item_delay_millis: u64,
}

// Rule — Delay provenance work for thirty seconds. Use the same I/O bound for each operation, with only item writes throttled.
#[cfg_attr(verus_keep_ghost, verus_spec(timing => ensures provenance_worker_timing_rule(timing)))]
pub fn provenance_worker_timing() -> ProvenanceWorkerTiming {
    ProvenanceWorkerTiming {
        startup_delay_seconds: 30,
        io_timeout_seconds: 15,
        scan_delay_millis: 0,
        item_delay_millis: 250,
    }
}

//! How one unit of segment work is named in the metrics.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PhaseStart {
    pub in_flight: bool,
    pub rollover: &'static str,
}

/// Only a reconciliation is counted while it runs.
#[cfg_attr(verus_keep_ghost, verus_spec(start =>
    ensures segment_phase_start_rule(phase, rollover, start),
))]
pub fn phase_start(phase: &str, rollover: bool) -> PhaseStart {
    PhaseStart {
        in_flight: phase == "reconcile",
        rollover: if rollover { "yes" } else { "no" },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkResult {
    Done,
    Recorded,
    Unknown,
    Conflict,
    SequenceConflict,
    Corrupt,
    Unavailable,
    OtherRefusal,
    Driver,
}

/// Every result has one fixed name. A refusal is never named as finished work.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures segment_work_outcome_rule(result, outcome),
))]
pub fn work_outcome(result: WorkResult) -> &'static str {
    match result {
        WorkResult::Done => "ok",
        WorkResult::Recorded => "recorded",
        WorkResult::Unknown => "unknown",
        WorkResult::Conflict | WorkResult::SequenceConflict => "conflict",
        WorkResult::Corrupt => "integrity",
        WorkResult::Unavailable => "unavailable",
        WorkResult::OtherRefusal => "refused",
        WorkResult::Driver => "driver",
    }
}

/// The distance has no sign. Evidence at its source counts as behind by zero.
#[cfg_attr(verus_keep_ghost, verus_spec(lag =>
    ensures segment_evidence_lag_rule(through, expected, lag),
))]
pub fn evidence_lag(through: i64, expected: i64) -> (u64, &'static str) {
    if through > expected {
        ((through as i128 - expected as i128) as u64, "ahead")
    } else {
        ((expected as i128 - through as i128) as u64, "behind")
    }
}

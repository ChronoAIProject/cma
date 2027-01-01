//! Time, evidence and output decisions for a measured custody preview.

use crate::sandbox_metrics::measured_evidence::{
    interval::{Quantity, Unresolved},
    EvidenceError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_preview_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures
    measured_preview_window_rule(from, to, window)
))]
pub fn measured_preview_window(from: u64, to: u64) -> Option<(u64, u64)> {
    match (from.checked_mul(1000), to.checked_mul(1000)) {
        (Some(lower), Some(upper)) => Some((lower, upper)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    requires rows < i64::MAX,
    ensures measured_preview_fetch_rule(rows, limit)
))]
pub fn measured_preview_fetch(rows: i64) -> i64 {
    rows + 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    measured_preview_scan_rule(rows, bytes, row_limit, byte_limit, allowed)
))]
pub fn measured_preview_scan(rows: usize, bytes: usize, row_limit: usize, byte_limit: usize) -> bool {
    rows <= row_limit && bytes <= byte_limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedSampleWrite {
    AddConflict,
    SetSample,
    ReplaceAndRefuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures
    measured_preview_retain_rule(conflict, sample, write)
))]
pub fn measured_preview_retain<T>(conflict: bool, sample: Option<&T>) -> RetainedSampleWrite {
    if conflict {
        RetainedSampleWrite::AddConflict
    } else if sample.is_some() {
        RetainedSampleWrite::ReplaceAndRefuse
    } else {
        RetainedSampleWrite::SetSample
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(distinct => ensures
    measured_preview_conflict_rule(check, distinct)
))]
pub fn measured_preview_conflict(check: Result<(), EvidenceError>) -> bool {
    matches!(check, Err(EvidenceError::ConflictingObservation))
}

#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures
    measured_preview_in_window_rule(from, to, timestamp, covered)
))]
pub fn measured_preview_in_window(from: u64, to: u64, timestamp: u64) -> bool {
    from <= timestamp && timestamp < to
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    requires from <= timestamp && timestamp < to ==> measured_index_single_answer_ready(compare),
    ensures measured_preview_select_series_rule(from, to, timestamp, compare, selected)
))]
pub fn measured_preview_select_series<E, Compare: FnOnce() -> Result<bool, E>>(
    from: u64,
    to: u64,
    timestamp: u64,
    compare: Compare,
) -> Result<bool, E> {
    if measured_preview_in_window(from, to, timestamp) {
        compare()
    } else {
        Ok(false)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(disputed => ensures
    measured_preview_disputed_rule(conflicts, disputed)
))]
pub fn measured_preview_disputed<T>(conflicts: &[T]) -> bool {
    !conflicts.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures
    measured_preview_status_rule(intervals, status)
))]
pub fn measured_preview_status(intervals: usize) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("preview");
        reveal_strlit("no_interval_coverage");
    }
    if intervals == 0 { "no_interval_coverage" } else { "preview" }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreviewInterval {
    Cpu { significand: u128, exponent: i16 },
    Bytes(u128),
    Unresolved(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(output => ensures
    measured_preview_interval_rule(interval, output)
))]
pub fn measured_preview_interval(interval: Result<Quantity, Unresolved>) -> PreviewInterval {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("attribution");
        reveal_strlit("coverage");
        reveal_strlit("counter_reset");
        reveal_strlit("precision");
        reveal_strlit("disputed");
    }
    match interval {
        Ok(Quantity::Cpu(value)) => PreviewInterval::Cpu {
            significand: value.significand, exponent: value.exponent,
        },
        Ok(Quantity::ByteMilliseconds(value)) => PreviewInterval::Bytes(value),
        Err(reason) => PreviewInterval::Unresolved(match reason {
            Unresolved::Attribution => "attribution",
            Unresolved::Coverage => "coverage",
            Unresolved::CounterReset => "counter_reset",
            Unresolved::Precision => "precision",
            Unresolved::Disputed => "disputed",
        }),
    }
}

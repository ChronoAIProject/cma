//! Bounds and selection for the request-local cold allocation cache.
use crate::range::Range;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_allocation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DAY: u64 = 86_400;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_EXPECTATIONS: usize = 100_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PREPARED_BYTES: usize = 64 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdAllocationAdmission {
    Busy,
    Decline,
    Prepare,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures
    cold_allocation_admission_rule(states, range, out)
))]
pub fn cold_allocation_admission(states: usize, range: Range) -> ColdAllocationAdmission {
    if states > 200 || range.to > i64::MAX as u64 || range.seconds() > 30 * DAY {
        ColdAllocationAdmission::Busy
    } else if states == 0 || range.from >= range.to || range.seconds() <= DAY {
        ColdAllocationAdmission::Decline
    } else {
        ColdAllocationAdmission::Prepare
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires from < through, through <= i64::MAX as u64,
    ensures cold_allocation_slice_end_rule(from, through, end)
))]
pub fn cold_allocation_slice_end(from: u64, through: u64) -> u64 {
    let elapsed_in_day = from % DAY;
    let next_midnight = from + (DAY - elapsed_in_day);
    next_midnight.min(through)
}

#[cfg_attr(verus_keep_ghost, verus_spec(slices =>
    requires range.from <= range.to, range.to <= i64::MAX as u64,
    ensures cold_allocation_slices_rule(range, slices@)
))]
pub fn cold_allocation_slices(range: Range) -> Vec<Range> {
    let mut slices = Vec::new();
    let mut from = range.from;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            range.from <= from <= range.to,
            range.to <= i64::MAX as u64,
            cold_allocation_slice_prefix(range, from, slices@),
        decreases range.to - from
    ))]
    while from < range.to {
        let to = cold_allocation_slice_end(from, range.to);
        slices.push(Range { from, to });
        from = to;
    }
    slices
}

#[cfg_attr(verus_keep_ghost, verus_spec(day =>
    requires timestamp <= i64::MAX as u64,
    ensures cold_allocation_day_rule(timestamp, day)
))]
pub fn cold_allocation_day(timestamp: u64) -> i64 {
    (timestamp - timestamp % DAY) as i64
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    cold_allocation_event_rule(started, ended, slice, selected)
))]
pub fn cold_allocation_event(started: u64, ended: u64, slice: Range) -> bool {
    (ended > slice.from || (started == slice.from && ended == slice.from)) && started < slice.to
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdAllocationOutput {
    Expectations,
    Bytes,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures
    cold_allocation_output_rule(kind, total, additional, out)
))]
pub fn cold_allocation_output(kind: ColdAllocationOutput, total: usize, additional: usize) -> (usize, bool) {
    let next = total.saturating_add(additional);
    let cap = match kind {
        ColdAllocationOutput::Expectations => MAX_EXPECTATIONS,
        ColdAllocationOutput::Bytes => MAX_PREPARED_BYTES,
    };
    (next, next <= cap)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdAllocationCacheOutcome {
    Prepared,
    Reused,
    Repaired,
}

#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    ensures cold_allocation_cache_outcome_rule(cached, states, days, out)
))]
pub fn cold_allocation_cache_outcome(cached: usize, states: usize, days: usize) -> ColdAllocationCacheOutcome {
    if cached == 0 {
        ColdAllocationCacheOutcome::Prepared
    } else if states.checked_mul(days) == Some(cached) {
        ColdAllocationCacheOutcome::Reused
    } else {
        ColdAllocationCacheOutcome::Repaired
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures
    cold_allocation_group_missing_rule(cached@, missing)
))]
pub fn cold_allocation_group_missing(cached: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= cached.len(),
            forall|previous: int| 0 <= previous < index ==> #[trigger] cached@[previous],
        decreases cached.len() - index
    ))]
    while index < cached.len() {
        if !cached[index] {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdAllocationCacheWrite<Projection> {
    Keep,
    Missing,
    Publish(Projection),
}

#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures
    cold_allocation_cache_write_rule(retained, prepared, out)
))]
pub fn cold_allocation_cache_write<Key, Projection>(
    retained: Option<Key>,
    prepared: Option<Projection>,
) -> ColdAllocationCacheWrite<Projection> {
    if retained.is_some() {
        ColdAllocationCacheWrite::Keep
    } else if let Some(projection) = prepared {
        ColdAllocationCacheWrite::Publish(projection)
    } else {
        ColdAllocationCacheWrite::Missing
    }
}

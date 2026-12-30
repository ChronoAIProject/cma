use super::Totals;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Fixed inclusive bounds preserve the 25 ms decision threshold without samples.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DURATION_BOUNDS_US: [u64; 10] = [
    1_000, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000, 1_000_000, 5_000_000,
];

/// Rule — Bucket a duration at the first inclusive bound, preserving nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(index => ensures duration_bucket_rule(nanos, index)))]
pub fn duration_bucket(nanos: u128) -> usize {
    if nanos <= DURATION_BOUNDS_US[0] as u128 * 1_000 {
        0
    } else if nanos <= DURATION_BOUNDS_US[1] as u128 * 1_000 {
        1
    } else if nanos <= DURATION_BOUNDS_US[2] as u128 * 1_000 {
        2
    } else if nanos <= DURATION_BOUNDS_US[3] as u128 * 1_000 {
        3
    } else if nanos <= DURATION_BOUNDS_US[4] as u128 * 1_000 {
        4
    } else if nanos <= DURATION_BOUNDS_US[5] as u128 * 1_000 {
        5
    } else if nanos <= DURATION_BOUNDS_US[6] as u128 * 1_000 {
        6
    } else if nanos <= DURATION_BOUNDS_US[7] as u128 * 1_000 {
        7
    } else if nanos <= DURATION_BOUNDS_US[8] as u128 * 1_000 {
        8
    } else if nanos <= DURATION_BOUNDS_US[9] as u128 * 1_000 {
        9
    } else {
        10
    }
}

/// Rule — Zero disables following. The final microsecond of a live window is included.
#[cfg_attr(verus_keep_ghost, verus_spec(emit => ensures follow_window_rule(until_us, event_us, emit)))]
pub fn follow_window_contains(until_us: u64, event_us: u64) -> bool {
    until_us != 0 && event_us <= until_us
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const MAX_GROUPS: usize = 1024;

/// Rule — At capacity only existing keys retain their own group.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures group_limit_rule(groups, full)))]
pub fn group_limit_reached(groups: usize) -> bool {
    groups >= MAX_GROUPS
}

/// Rule — The ordinary summary window is ready at ten seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures summary_window_rule(elapsed_ns, ready)))]
pub fn window_ready(elapsed_ns: u128) -> bool {
    elapsed_ns >= 10_000_000_000
}

/// Rule — Preserve the whole microsecond count up to the unsigned counter ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(micros => ensures bounded_micros_rule(whole_us, micros)))]
pub fn bounded_micros(whole_us: u128) -> u64 {
    whole_us.min(u128::from(u64::MAX)) as u64
}

/// Rule — Count this observation exactly once and saturate each sum independently.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    sample_totals_rule(*old(totals), *final(totals), micros, docs, failed, command, outcome_known)
))]
pub fn record_sample(
    totals: &mut Totals,
    micros: u64,
    docs: Option<u64>,
    failed: bool,
    command: bool,
    outcome_known: bool,
) {
    totals.count = totals.count.saturating_add(1);
    totals.total_us = totals.total_us.saturating_add(micros);
    totals.max_us = totals.max_us.max(micros);
    totals.docs = totals.docs.saturating_add(docs.unwrap_or(0));
    totals.docs_known = totals
        .docs_known
        .saturating_add(if docs.is_some() { 1 } else { 0 });
    totals.outcomes_unknown = totals
        .outcomes_unknown
        .saturating_add(if command && !outcome_known { 1 } else { 0 });
    totals.failures = totals.failures.saturating_add(if failed { 1 } else { 0 });
}

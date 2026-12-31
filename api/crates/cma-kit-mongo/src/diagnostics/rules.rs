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

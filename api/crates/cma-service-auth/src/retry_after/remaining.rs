#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remaining_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NANOS_PER_SECOND: u128 = 1_000_000_000;

/// Rule — Subtract elapsed time, floor at zero, and keep the full duration range.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires delay <= u64::MAX as u128 * NANOS_PER_SECOND + (NANOS_PER_SECOND - 1),
    ensures retry_duration_rule(delay, elapsed, result)
))]
pub fn remaining_parts(delay: u128, elapsed: u128) -> (u64, u32) {
    let remaining = delay.saturating_sub(elapsed);
    (
        (remaining / NANOS_PER_SECOND) as u64,
        (remaining % NANOS_PER_SECOND) as u32,
    )
}

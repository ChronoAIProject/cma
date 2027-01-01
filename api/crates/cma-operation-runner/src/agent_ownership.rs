//! Admit a write to an Agent Manager member document and open its session.

pub mod member_admission;
mod member_session;
pub mod member_session_rules;
pub mod member_timing;
pub mod member_turns;

use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STORE_DEADLINE_MS: u64 = 2_000;

// formal: blocked — Sample both saturating Tokio durations and apply signed_duration_difference_ns to their exact seconds and fractional nanoseconds. | ownership::lease_span_is_strictly_positive
pub fn remaining_ns(deadline: Instant, sample: Instant) -> i128 {
    let ahead = deadline.saturating_duration_since(sample);
    let behind = sample.saturating_duration_since(deadline);
    crate::ownership::signed_duration_difference_ns(
        (ahead.as_secs(), ahead.subsec_nanos()),
        (behind.as_secs(), behind.subsec_nanos()),
    )
}

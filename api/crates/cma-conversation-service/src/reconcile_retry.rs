//! Retry pacing for an unsuccessful reconciliation, derived from the retained failure count.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconcile_retry_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DEFERRED: usize = 4_096;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetryAfterInvalidation {
    pub remember: Option<u32>,
    pub delay_ms: u64,
}

// Rule — Advance the remembered failure count up to six and cap the reconciliation retry at five seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_after_invalidation_rule(enabled, previous, cache_size, &result)))]
pub fn retry_after_invalidation(
    enabled: bool,
    previous: Option<u32>,
    cache_size: usize,
) -> RetryAfterInvalidation {
    if !enabled {
        return RetryAfterInvalidation {
            remember: None,
            delay_ms: 0,
        };
    }
    let (count, delay_ms) = match previous {
        None | Some(0) => (1, 250),
        Some(1) => (2, 500),
        Some(2) => (3, 1_000),
        Some(3) => (4, 2_000),
        Some(4) => (5, 4_000),
        Some(_) => (6, 5_000),
    };
    let remember = if cache_size < MAX_DEFERRED || previous.is_some() {
        Some(count)
    } else {
        None
    };
    RetryAfterInvalidation { remember, delay_ms }
}

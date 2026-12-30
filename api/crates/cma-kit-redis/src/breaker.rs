#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("breaker_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Retry {
    pub due_at: u64,
    pub delay_ms: u64,
}

/// Project the monotonic clock's elapsed milliseconds into the retry clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_millis_rule(elapsed, result)))]
pub fn bounded_millis(elapsed: u128) -> u64 {
    if elapsed > u64::MAX as u128 {
        u64::MAX
    } else {
        elapsed as u64
    }
}

/// First connection attempt can start immediately.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_retry_rule(result)))]
pub fn initial_retry() -> Retry {
    Retry {
        due_at: 0,
        delay_ms: 250,
    }
}

/// One refused attempt postpones the next and doubles backoff up to two seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_after_failure_rule(now, delay_ms, result)))]
pub fn retry_after_failure(now: u64, delay_ms: u64) -> Retry {
    let delay = delay_ms.clamp(250, 2_000);
    Retry {
        due_at: now.saturating_add(delay),
        delay_ms: (delay * 2).min(2_000),
    }
}

/// A retry may start at its deadline, with an overflowing deadline failing closed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_due_rule(now, due_at, result)))]
pub fn retry_due(now: u64, due_at: u64) -> bool {
    due_at < u64::MAX && now >= due_at
}

/// A queued hint can publish while its delivery window is still open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures may_publish_rule(remaining_ns, now_ms, due_at_ms, result)))]
pub fn may_publish(remaining_ns: u128, now_ms: u64, due_at_ms: u64) -> bool {
    remaining_ns > 0 && retry_due(now_ms, due_at_ms)
}

/// Milliseconds to a finite retry deadline. A saturated deadline never opens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_wait_rule(now, due_at, result)))]
pub fn retry_wait(now: u64, due_at: u64) -> Option<u64> {
    if due_at == u64::MAX {
        return None;
    }
    Some(due_at.saturating_sub(now))
}

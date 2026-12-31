//! Monotonic provider backoff without adding unbounded durations to an Instant.
use std::time::Duration;
use tokio::time::Instant;

mod order;
mod remaining;
mod rounding;

#[cfg(verus_keep_ghost)]
include!("retry_after_spec.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryAfter {
    observed: Instant,
    delay: Duration,
}
impl RetryAfter {
    // formal: no decision — Record the original delay and the current monotonic instant.
    pub fn after(delay: Duration) -> Self {
        Self {
            observed: Instant::now(),
            delay,
        }
    }
    // formal: core — Reconstruct the exact remaining Duration from the two full-width samples. | monotonic clock | Tokio supplies the elapsed time and Duration supplies normalized nanoseconds. | retry_after::remaining::remaining_parts
    pub fn remaining(self) -> Duration {
        let (seconds, nanoseconds) =
            remaining::remaining_parts(self.delay.as_nanos(), self.observed.elapsed().as_nanos());
        Duration::new(seconds, nanoseconds)
    }
    // formal: core — Round the remaining duration up to whole seconds with a minimum of one. | retry_after::rounding::rounded_seconds
    pub fn seconds(self) -> u64 {
        let remaining = self.remaining();
        rounding::rounded_seconds(remaining.as_secs(), remaining.subsec_nanos() != 0)
    }

    // formal: core — Sample in argument order and retain the larger remaining delay, with the first winning ties. | retry_after::order::keep_first
    pub fn later(self, other: Self) -> Self {
        let first = self.remaining();
        let second = other.remaining();
        if order::keep_first(first.as_nanos(), second.as_nanos()) {
            self
        } else {
            other
        }
    }
}

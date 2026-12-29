//! Monotonic provider backoff without adding unbounded durations to an Instant.
use std::time::Duration;
use tokio::time::Instant;

mod order;
mod rounding;

#[cfg(verus_keep_ghost)]
include!("retry_after_spec.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryAfter {
    observed: Instant,
    delay: Duration,
}
impl RetryAfter {
    // formal: no decision — Record the supplied duration and current monotonic clock sample.
    pub fn after(delay: Duration) -> Self {
        Self {
            observed: Instant::now(),
            delay,
        }
    }
    pub fn remaining(self) -> Duration {
        self.delay.saturating_sub(self.observed.elapsed())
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

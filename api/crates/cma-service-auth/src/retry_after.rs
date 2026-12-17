//! Monotonic provider backoff without adding unbounded durations to an Instant.
use std::time::Duration;
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryAfter {
    observed: Instant,
    delay: Duration,
}
impl RetryAfter {
    pub fn after(delay: Duration) -> Self {
        Self {
            observed: Instant::now(),
            delay,
        }
    }
    pub fn remaining(self) -> Duration {
        self.delay.saturating_sub(self.observed.elapsed())
    }
    pub fn seconds(self) -> u64 {
        let remaining = self.remaining();
        remaining
            .as_secs()
            .saturating_add(u64::from(remaining.subsec_nanos() > 0))
            .max(1)
    }
    pub fn later(self, other: Self) -> Self {
        if self.remaining() >= other.remaining() {
            self
        } else {
            other
        }
    }
}

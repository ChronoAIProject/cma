use std::time::SystemTime;

use tokio::time::Instant;

pub(super) struct CaptureClock {
    started_at: SystemTime,
    started: Instant,
}

impl CaptureClock {
    pub(super) fn new(started_at: SystemTime) -> Self {
        Self {
            started_at,
            started: Instant::now(),
        }
    }

    pub(super) fn now(&self) -> SystemTime {
        self.started_at + self.started.elapsed()
    }
}

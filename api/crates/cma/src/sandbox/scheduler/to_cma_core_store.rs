//! Definitions that move to `cma-core-store`.

use super::*;

pub(super) const MAX_PENDING_RETRY_WAKES: usize = 256;

pub(super) const RETRY_CLOCK_SKEW_CAP: Duration = Duration::from_secs(5);

pub(super) const RETRY_WAKE_JITTER_MARGIN: Duration = Duration::from_millis(10);

/// Coalesced process-local delayed wake hints for `SandboxScheduler`.
/// Durable `op_retry_at_ms` in MongoDB remains the sole authority; this wakes
/// the local scheduler right at `ready_at` instead of waiting for the 3s sweep.
#[derive(Default)]
pub(crate) struct RetryWake {
    pub(super) deadlines: Mutex<BTreeSet<Instant>>,
    pub(super) changed: Notify,
}

impl RetryWake {
    pub(crate) fn schedule(&self, ready_at: Instant) {
        let mut deadlines = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        let previous = deadlines.first().copied();
        if deadlines.len() >= MAX_PENDING_RETRY_WAKES {
            if deadlines.last().is_some_and(|&latest| ready_at >= latest) {
                return;
            }
            deadlines.pop_last();
        }
        deadlines.insert(ready_at);
        let earlier = previous.is_none_or(|current| ready_at < current);
        drop(deadlines);
        if earlier {
            self.changed.notify_one();
        }
    }

    /// Arm a retry wake that respects both the caller's monotonic server-clock
    /// deadline (`wake_at`) and local wall-clock discovery (`op_retry_at_ms <= now_ms`),
    /// with a small cushion for sub-10ms Mongo RTT / clock jitter.
    pub(crate) fn schedule_with_wall_clock(&self, wake_at: Instant, ready_at_ms: i64) {
        let now_instant = Instant::now();
        let server_wait = wake_at.saturating_duration_since(now_instant);
        let local_wait = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .and_then(|local_now_ms| {
                u64::try_from(ready_at_ms.saturating_sub(local_now_ms).max(0)).ok()
            })
            .map(Duration::from_millis)
            .filter(|local| local.abs_diff(server_wait) <= RETRY_CLOCK_SKEW_CAP)
            .unwrap_or(Duration::ZERO);
        let wait = server_wait.max(local_wait);
        let target = if wait.is_zero() {
            now_instant
        } else {
            now_instant
                .checked_add(wait.saturating_add(RETRY_WAKE_JITTER_MARGIN))
                .unwrap_or(wake_at)
        };
        self.schedule(target);
    }

    pub(super) fn earliest(&self) -> Option<Instant> {
        self.deadlines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .first()
            .copied()
    }

    pub(super) fn take_due(&self, now: Instant) -> bool {
        let mut deadlines = self.deadlines.lock().unwrap_or_else(|e| e.into_inner());
        let mut due = false;
        while deadlines.first().is_some_and(|&deadline| deadline <= now) {
            deadlines.pop_first();
            due = true;
        }
        due
    }
}

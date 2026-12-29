//! Bounded process-local pacing, never durable authority or completion evidence.
use crate::reconcile_retry::{retry_after_invalidation, MAX_DEFERRED};
use layer2_core::ids::AgentCommandId;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

pub const RECONCILE_AUDIT_INTERVAL: Duration = Duration::from_secs(300);
const STREAMING_RECHECK: Duration = Duration::from_secs(5);

pub struct ReconcileSchedule {
    enabled: bool,
    last_fold: HashMap<AgentCommandId, Instant>,
    failures: HashMap<AgentCommandId, (u32, Instant)>,
}

impl ReconcileSchedule {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            last_fold: HashMap::new(),
            failures: HashMap::new(),
        }
    }

    pub fn prune(&mut self, now: Instant) {
        self.last_fold
            .retain(|_, folded| now.duration_since(*folded) < RECONCILE_AUDIT_INTERVAL);
        self.failures
            .retain(|_, (_, failed)| now.duration_since(*failed) < RECONCILE_AUDIT_INTERVAL);
    }

    pub fn current(&self, id: &AgentCommandId, now: Instant, streaming: bool) -> bool {
        let interval = if streaming {
            STREAMING_RECHECK
        } else {
            RECONCILE_AUDIT_INTERVAL
        };
        self.enabled
            && self
                .last_fold
                .get(id)
                .is_some_and(|folded| now.duration_since(*folded) < interval)
    }

    pub fn succeeded(&mut self, id: &AgentCommandId, now: Instant) {
        self.failures.remove(id);
        if self.enabled && (self.last_fold.len() < MAX_DEFERRED || self.last_fold.contains_key(id))
        {
            self.last_fold.insert(id.clone(), now);
        }
    }

    // formal: open — Read and update the process-local HashMap; apply the proved retry plan only after invalidating the confirmed fold. | reconcile_retry::retry_after_invalidation
    pub fn failed(&mut self, id: &AgentCommandId, now: Instant) -> Duration {
        // A failed audit must be retried even if a previous fold is recent.
        self.last_fold.remove(id);
        let previous = self.failures.get(id).map(|(count, _)| *count);
        let retry = retry_after_invalidation(self.enabled, previous, self.failures.len());
        if let Some(failures) = retry.remember {
            self.failures.insert(id.clone(), (failures, now));
        }
        Duration::from_millis(retry.delay_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn streaming_progress_cannot_extend_the_last_confirmed_fold() {
        let mut schedule = ReconcileSchedule::new(true);
        let id = AgentCommandId("cmd_stream".into());
        let now = Instant::now();
        assert!(!schedule.current(&id, now, true));
        schedule.succeeded(&id, now);
        for _ in 0..4 {
            tokio::time::advance(Duration::from_secs(1)).await;
            assert!(schedule.current(&id, Instant::now(), true));
        }
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!schedule.current(&id, Instant::now(), true));
        assert!(schedule.current(&id, Instant::now(), false));
        schedule.succeeded(&id, Instant::now());
        schedule.failed(&id, Instant::now());
        assert!(!schedule.current(&id, Instant::now(), true));
    }

    #[tokio::test(start_paused = true)]
    async fn full_caches_require_folds_and_expire_without_growing() {
        let mut schedule = ReconcileSchedule::new(true);
        let now = Instant::now();
        for index in 0..=MAX_DEFERRED {
            schedule.succeeded(&AgentCommandId(format!("cmd_{index}")), now);
        }
        assert_eq!(schedule.last_fold.len(), MAX_DEFERRED);
        assert!(!schedule.current(&AgentCommandId(format!("cmd_{MAX_DEFERRED}")), now, false));
        for index in 0..=MAX_DEFERRED {
            assert_eq!(
                schedule.failed(&AgentCommandId(format!("cmd_{index}")), now),
                Duration::from_millis(250)
            );
        }
        assert!(schedule.last_fold.is_empty());
        assert_eq!(schedule.failures.len(), MAX_DEFERRED);
        tokio::time::advance(RECONCILE_AUDIT_INTERVAL).await;
        schedule.prune(Instant::now());
        assert!(schedule.failures.is_empty());
        schedule.succeeded(&AgentCommandId("new".into()), Instant::now());
        assert!(schedule.current(&AgentCommandId("new".into()), Instant::now(), false));
    }
}

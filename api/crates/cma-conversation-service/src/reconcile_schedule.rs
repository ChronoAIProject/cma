//! Bounded process-local pacing, never durable authority or completion evidence.
use crate::reconcile_retry::{
    confirmed_fold_is_fresh, retry_after_invalidation, successful_fold_plan, SuccessfulFoldPlan,
    RECONCILE_AUDIT_SECONDS,
};
use layer2_core::ids::AgentCommandId;
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::Instant;

pub const RECONCILE_AUDIT_INTERVAL: Duration = Duration::from_secs(RECONCILE_AUDIT_SECONDS);

pub struct ReconcileSchedule {
    enabled: bool,
    last_fold: HashMap<AgentCommandId, Instant>,
    failures: HashMap<AgentCommandId, (u32, Instant)>,
}

impl ReconcileSchedule {
    // formal: no decision — Store the supplied enable flag and initialize both process-local maps empty.
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            last_fold: HashMap::new(),
            failures: HashMap::new(),
        }
    }

    // formal: core — Retain each cache entry through the checked freshness predicate on its original elapsed time. | reconcile_retry::confirmed_fold_is_fresh
    pub fn prune(&mut self, now: Instant) {
        self.last_fold.retain(|_, folded| {
            confirmed_fold_is_fresh(true, Some(now.duration_since(*folded).as_secs()), false)
        });
        self.failures.retain(|_, (_, failed)| {
            confirmed_fold_is_fresh(true, Some(now.duration_since(*failed).as_secs()), false)
        });
    }

    // formal: core — Project the age of the last confirmed fold from Tokio Instant and the cache. | reconcile_retry::confirmed_fold_is_fresh
    pub fn current(&self, id: &AgentCommandId, now: Instant, streaming: bool) -> bool {
        let age = self
            .last_fold
            .get(id)
            .map(|folded| now.duration_since(*folded).as_secs());
        confirmed_fold_is_fresh(self.enabled, age, streaming)
    }

    // formal: core — Apply the success plan to the process-local failure and fold caches. | reconcile_retry::successful_fold_plan
    pub fn succeeded(&mut self, id: &AgentCommandId, now: Instant) {
        let plan = successful_fold_plan(self.enabled, self.last_fold.len());
        self.failures.remove(id);
        match plan {
            SuccessfulFoldPlan::ClearFailures => {}
            SuccessfulFoldPlan::ClearFailuresThenInsertFold => {
                self.last_fold.insert(id.clone(), now);
            }
            SuccessfulFoldPlan::ClearFailuresThenRefreshExistingFold => {
                if let Some(folded) = self.last_fold.get_mut(id) {
                    *folded = now;
                }
            }
        }
    }

    // formal: core — Invalidate the confirmed fold and apply the retry plan to the process-local HashMap. | reconcile_retry::retry_after_invalidation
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
    use crate::reconcile_retry::MAX_DEFERRED;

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

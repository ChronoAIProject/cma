//! Independent keyed quotas with shared periodic cleanup.

use std::{
    hash::Hash,
    num::NonZeroU64,
    sync::atomic::{AtomicU64, Ordering},
};

use governor::{clock::Clock, DefaultKeyedRateLimiter, Quota, RateLimiter};

use crate::{outgoing::retry_after_seconds, rules};

pub struct KeyedBudgets<K: Hash + Eq + Clone, const N: usize> {
    limiters: [DefaultKeyedRateLimiter<K>; N],
    decisions: AtomicU64,
    cleanup_interval: NonZeroU64,
}

impl<K: Hash + Eq + Clone, const N: usize> KeyedBudgets<K, N> {
    /// Set the cleanup interval and the ordinal of the first call to `maintain`.
    // formal: no decision — Construct one governor limiter per supplied quota and initialize the cleanup counter at the supplied ordinal.
    pub fn new(quotas: [Quota; N], cleanup_interval: NonZeroU64, first_ordinal: u64) -> Self {
        Self {
            limiters: quotas.map(RateLimiter::keyed),
            decisions: AtomicU64::new(first_ordinal),
            cleanup_interval,
        }
    }

    /// Check one quota. An unknown slot returns `None` without charging a key.
    /// A rate refusal carries the rounded HTTP retry delay in seconds.
    // formal: blocked — governor supplies the selected quota result and wait duration to the verified selection and rounding rules. | keyed_budgets_separate_keys_and_slots
    pub fn check(&self, slot: usize, key: &K) -> Option<Result<(), u64>> {
        let limiter = rules::keyed_budget_at(&self.limiters, slot)?;
        Some(
            limiter.check_key(key).map_err(|refusal| {
                retry_after_seconds(refusal.wait_time_from(limiter.clock().now()))
            }),
        )
    }

    /// Count one check and sweep all quotas when the configured ordinal is due.
    // formal: blocked — AtomicU64 supplies the wrapping decision ordinal and governor removes obsolete keys under the verified cleanup rule. | keyed_budgets_separate_keys_and_slots
    pub fn maintain(&self) {
        let ordinal = self.decisions.fetch_add(1, Ordering::Relaxed);
        if let Some(limiters) =
            rules::keyed_cleanup_plan(&self.limiters, ordinal, self.cleanup_interval.get())
        {
            for limiter in limiters {
                limiter.retain_recent();
            }
        }
    }
}

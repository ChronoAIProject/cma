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
    // formal: core — Keep every quota in order and initialize cleanup from the supplied period and ordinal. | rules::keyed_budget_inputs
    pub fn new(quotas: [Quota; N], cleanup_interval: NonZeroU64, first_ordinal: u64) -> Self {
        let (quotas, cleanup_interval, first_ordinal) =
            rules::keyed_budget_inputs(quotas, cleanup_interval, first_ordinal);
        Self {
            limiters: quotas.map(RateLimiter::keyed),
            decisions: AtomicU64::new(first_ordinal),
            cleanup_interval,
        }
    }

    /// Check one quota. An unknown slot returns `None` without charging a key.
    /// A rate refusal carries the rounded HTTP retry delay in seconds.
    // formal: core — Check the verified slot with the original key and round the governor wait. | rules::keyed_budget_at
    pub fn check(&self, slot: usize, key: &K) -> Option<Result<(), u64>> {
        let limiter = rules::keyed_budget_at(&self.limiters, slot)?;
        Some(
            limiter.check_key(key).map_err(|refusal| {
                retry_after_seconds(refusal.wait_time_from(limiter.clock().now()))
            }),
        )
    }

    /// Count one check and sweep all quotas when the configured ordinal is due.
    // formal: core — Pass the original atomic maintenance ordinal to the verified cleanup plan. | rules::keyed_cleanup_plan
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

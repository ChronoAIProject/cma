//! Retry pacing for an unsuccessful reconciliation, derived from the retained failure count.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconcile_retry_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DEFERRED: usize = 4_096;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetryAfterInvalidation {
    pub remember: Option<u32>,
    pub delay_ms: u64,
}

// Rule — Advance the remembered failure count up to six and cap the reconciliation retry at five seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_after_invalidation_rule(enabled, previous, cache_size, &result)))]
pub fn retry_after_invalidation(
    enabled: bool,
    previous: Option<u32>,
    cache_size: usize,
) -> RetryAfterInvalidation {
    if !enabled {
        return RetryAfterInvalidation {
            remember: None,
            delay_ms: 0,
        };
    }
    let (count, delay_ms) = match previous {
        None | Some(0) => (1, 250),
        Some(1) => (2, 500),
        Some(2) => (3, 1_000),
        Some(3) => (4, 2_000),
        Some(4) => (5, 4_000),
        Some(_) => (6, 5_000),
    };
    let remember = if cache_size < MAX_DEFERRED || previous.is_some() {
        Some(count)
    } else {
        None
    };
    RetryAfterInvalidation { remember, delay_ms }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const RECONCILE_AUDIT_SECONDS: u64 = 300;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const STREAMING_RECHECK_SECONDS: u64 = 5;

// Rule — An enabled schedule may skip an audit only while its last confirmed fold is fresh.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_fold_freshness_rule(enabled, age_seconds, streaming, result)))]
pub fn confirmed_fold_is_fresh(enabled: bool, age_seconds: Option<u64>, streaming: bool) -> bool {
    let limit = if streaming {
        STREAMING_RECHECK_SECONDS
    } else {
        RECONCILE_AUDIT_SECONDS
    };
    enabled && matches!(age_seconds, Some(age_seconds) if age_seconds < limit)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuccessfulFoldPlan {
    ClearFailures,
    ClearFailuresThenInsertFold,
    ClearFailuresThenRefreshExistingFold,
}

// Rule — Every successful fold clears backoff; remembering it is bounded and refreshes existing entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures successful_fold_plan_rule(enabled, cache_size, result)))]
pub fn successful_fold_plan(enabled: bool, cache_size: usize) -> SuccessfulFoldPlan {
    if !enabled {
        SuccessfulFoldPlan::ClearFailures
    } else if cache_size < MAX_DEFERRED {
        SuccessfulFoldPlan::ClearFailuresThenInsertFold
    } else {
        SuccessfulFoldPlan::ClearFailuresThenRefreshExistingFold
    }
}

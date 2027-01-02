//! Warm-pool gauge values before their conversion to floating point.

use crate::warm_pool::WarmPoolStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("metrics_policy_spec.rs");

/// A target without a provider observation reports zero ready replicas.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures observed_ready_replicas_rule(observed, r)))]
pub fn observed_ready_replicas(observed: Option<u32>) -> u32 {
    observed.unwrap_or(0)
}

/// Time since a draining target became eligible to retire, bounded to signed milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures draining_age_ms_rule(status, eligible_at, now_ms, r)))]
pub fn draining_age_ms(status: WarmPoolStatus, eligible_at: Option<i64>, now_ms: i64) -> i64 {
    if !matches!(status, WarmPoolStatus::Draining) {
        return 0;
    }
    let Some(eligible_at) = eligible_at else {
        return 0;
    };
    if now_ms <= eligible_at {
        return 0;
    }
    match now_ms.checked_sub(eligible_at) {
        Some(age) => age,
        None => i64::MAX,
    }
}

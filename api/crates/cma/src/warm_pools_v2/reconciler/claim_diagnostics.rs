//! Report prolonged drain claim waits without taking custody of a pool.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

use cma_pools::reconcile_pool_policy::{plan_drain_claim_diagnostic, DrainClaimDiagnosticPlan};
use layer2_core::warm_pool::WarmPoolTarget;
use moka::sync::Cache;

use super::super::ports::PoolStore;

const TRACKED_POOLS: u64 = 1024;
const READ_BUDGET: Duration = Duration::from_secs(2);

struct ReportState {
    first_wait_ms: i64,
    reported: AtomicBool,
}

pub(super) struct DrainClaimDiagnostics(Cache<String, Arc<ReportState>>);

impl Default for DrainClaimDiagnostics {
    // formal: blocked — Allocate an empty cache with the fixed diagnostic capacity. | moka::sync::Cache::new | The constructor supplies 1,024 directly and makes no selection. | warm_pools_v2::reconciler::claim_diagnostics::tests::diagnostic_cache_starts_empty_with_the_exact_capacity
    fn default() -> Self {
        Self(Cache::new(TRACKED_POOLS))
    }
}

impl DrainClaimDiagnostics {
    // formal: blocked — Report one prolonged wait for the claims of a draining pool. | moka cache and async PoolStore trait | cma_pools::reconcile_pool_policy::plan_drain_claim_diagnostic decides before the cache is read and again with the first wait. | warm_pools_v2::tests::reconciler_tests::draining_claim_diagnostic_reports_once_after_a_cooldown
    pub(super) async fn report(&self, store: &dyn PoolStore, target: &WarmPoolTarget, now_ms: i64) {
        let plan = |first_wait_ms| {
            plan_drain_claim_diagnostic(
                target.status,
                target.active_claims,
                first_wait_ms,
                target.retire_eligible_after_ms,
                now_ms,
            )
        };
        if plan(None) == DrainClaimDiagnosticPlan::Skip {
            return;
        }
        let state = self
            .0
            .entry_by_ref(&target.pool_id)
            .or_insert_with(|| {
                Arc::new(ReportState {
                    first_wait_ms: now_ms,
                    reported: AtomicBool::new(false),
                })
            })
            .into_value();
        // A live member can time its observed wait from the first pass.
        // After a roll, an older durable retirement deadline establishes
        // that the pool has already been draining for at least that long.
        if plan(Some(state.first_wait_ms)) != DrainClaimDiagnosticPlan::ReadOnce
            || state.reported.swap(true, Ordering::Relaxed)
        {
            return;
        }
        let (lookup, guards) = match tokio::time::timeout(
            READ_BUDGET,
            store.pending_claim_diagnostics(&target.pool_id),
        )
        .await
        {
            Ok(Ok(guards)) => (
                "ok",
                serde_json::to_string(&guards).unwrap_or_else(|_| "[]".into()),
            ),
            Ok(Err(_)) => ("unavailable", "[]".into()),
            Err(_) => ("timed_out", "[]".into()),
        };
        tracing::warn!(
            parent: None,
            pool_id = %target.pool_id,
            active_claims = target.active_claims,
            lookup,
            guards = %guards,
            "warm_pool_v2_drain_claim_wait"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::DrainClaimDiagnostics;

    #[test]
    fn diagnostic_cache_starts_empty_with_the_exact_capacity() {
        let diagnostics = DrainClaimDiagnostics::default();
        assert_eq!(diagnostics.0.policy().max_capacity(), Some(1024));
        assert_eq!(diagnostics.0.entry_count(), 0);
    }
}

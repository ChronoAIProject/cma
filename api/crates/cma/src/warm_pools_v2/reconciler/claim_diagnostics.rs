//! Report prolonged drain claim waits without taking custody of a pool.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

use layer2_core::warm_pool::{WarmPoolStatus, WarmPoolTarget, DEFAULT_SUPERSEDED_COOLDOWN_MS};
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
    // formal: no decision — Construct the controller's bounded diagnostic cache.
    fn default() -> Self {
        Self(Cache::new(TRACKED_POOLS))
    }
}

impl DrainClaimDiagnostics {
    // formal: open — Gate an observational log and bound its asynchronous read.
    pub(super) async fn report(&self, store: &dyn PoolStore, target: &WarmPoolTarget, now_ms: i64) {
        if target.status != WarmPoolStatus::Draining || target.active_claims == 0 {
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
        let since = target
            .retire_eligible_after_ms
            .unwrap_or(state.first_wait_ms)
            .min(state.first_wait_ms);
        if now_ms.saturating_sub(since) <= DEFAULT_SUPERSEDED_COOLDOWN_MS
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

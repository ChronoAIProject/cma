//! Shard-filtered scheduling for the pool target reconciler.
//!
//! Each member reconciles only the targets whose `pool_shard_id` bucket it owns
//! under the shared placement. Passes run on post-commit wakeups and provider
//! cache changes; a bounded safety sweep and the earliest drain cooldown or
//! cold idle TTL are the only timers, so a quiet deployment issues two indexed
//! reads per sweep.
use std::sync::Arc;
use std::time::Duration;

use futures_util::{stream, StreamExt};
use layer2_core::warm_pool::{LaneRelease, WarmPoolLane};
use tokio::sync::{watch, Notify};
use tokio::time::Instant;

use super::ports::{now_ms, OwnedShards, PoolStore, ShardOwnership, WarmPoolV2Error};
use super::reconciler::{PoolStep, PoolTargetReconciler};
use super::ArmedWake;
use crate::agent_manager::shard_router::DispatchRouting;

/// Concurrent target reconciles one member runs in a pass.
pub(crate) const MAX_CONCURRENT_RECONCILES: usize = 8;
/// Fallback sweep when no wakeup arrives.
pub(crate) const SAFETY_SWEEP: Duration = Duration::from_secs(30);

/// Outcome of one scheduling pass.
#[derive(Debug, Default)]
pub(crate) struct PassReport {
    pub(crate) steps: Vec<(String, Result<PoolStep, WarmPoolV2Error>)>,
    /// The earliest time an owned target asked to be revisited.
    pub(crate) next_due_ms: Option<i64>,
}

pub(crate) struct ReconcileScheduler {
    store: Arc<dyn PoolStore>,
    reconciler: Arc<PoolTargetReconciler>,
    shards: Arc<dyn ShardOwnership>,
}

impl ReconcileScheduler {
    pub(crate) fn new(
        store: Arc<dyn PoolStore>,
        reconciler: Arc<PoolTargetReconciler>,
        shards: Arc<dyn ShardOwnership>,
    ) -> Self {
        Self {
            store,
            reconciler,
            shards,
        }
    }

    /// Reconcile every owned non-retired target once.
    pub(crate) async fn pass(&self, now_ms: i64) -> Result<PassReport, WarmPoolV2Error> {
        let Some(owned) = self.shards.owned() else {
            return Ok(PassReport::default());
        };
        if owned.buckets.is_empty() {
            return Ok(PassReport::default());
        }
        let targets = self.store.pool_targets(&owned.buckets).await?;
        let lane_buckets: Vec<u16> = WarmPoolLane::ALL
            .into_iter()
            .map(WarmPoolLane::shard_id)
            .collect();
        let lanes: Vec<LaneRelease> = self.store.lane_releases(&lane_buckets).await?;
        let owned_targets = targets
            .into_iter()
            .filter(|record| owned.owns(record.target.shard_id));
        let outcomes: Vec<(String, Option<i64>, Result<PoolStep, WarmPoolV2Error>)> =
            stream::iter(owned_targets)
                .map(|record| {
                    let lanes = &lanes;
                    let owned: &OwnedShards = &owned;
                    async move {
                        let busy_until = record
                            .target
                            .op_lease
                            .as_ref()
                            .map(|lease| lease.lease_until_ms);
                        let step = self
                            .reconciler
                            .reconcile(&record, lanes, &owned.member_id, now_ms)
                            .await;
                        let retry_at = match &step {
                            Ok(PoolStep::Busy) => busy_until,
                            Ok(other) => other.retry_at_ms(),
                            Err(_) => None,
                        };
                        (record.target.pool_id, retry_at, step)
                    }
                })
                .buffer_unordered(MAX_CONCURRENT_RECONCILES)
                .collect()
                .await;
        let next_due_ms = outcomes
            .iter()
            .filter_map(|(_, retry_at, _)| *retry_at)
            .min();
        let steps = outcomes
            .into_iter()
            .map(|(pool_id, _, step)| (pool_id, step))
            .collect();
        Ok(PassReport { steps, next_due_ms })
    }

    /// Run passes until `stop` turns true.
    pub(crate) async fn run(
        self: Arc<Self>,
        pool_wake: Arc<Notify>,
        provider_changed: Option<Arc<Notify>>,
        mut stop: watch::Receiver<bool>,
    ) {
        while !*stop.borrow() {
            // Armed before the pass, so a watch delta that lands while it runs still wakes
            // the wait below instead of waiting for the safety sweep.
            let provider = ArmedWake::arm(provider_changed.as_deref());
            let started_ms = now_ms();
            let next_due_ms = match self.pass(started_ms).await {
                Ok(report) => {
                    for (pool_id, step) in &report.steps {
                        match step {
                            Ok(PoolStep::Steady | PoolStep::IdleUntil(_)) => {}
                            Ok(step) => {
                                tracing::debug!(%pool_id, ?step, "warm pool target reconcile step");
                            }
                            Err(error) => {
                                tracing::warn!(%pool_id, %error, "warm pool target reconcile failed");
                            }
                        }
                    }
                    report.next_due_ms
                }
                Err(error) => {
                    tracing::warn!(%error, "warm pool reconcile pass failed");
                    None
                }
            };
            // Read both clocks together so a long pass does not delay every revisit.
            let deadline = next_deadline(now_ms(), next_due_ms, Instant::now());
            tokio::select! {
                changed = stop.changed() => if changed.is_err() { break },
                () = pool_wake.notified() => {}
                () = provider.wait() => {}
                () = tokio::time::sleep_until(deadline) => {}
            }
        }
    }
}

/// The sooner of the safety sweep and the earliest requested revisit.
pub(crate) fn next_deadline(now_ms: i64, next_due_ms: Option<i64>, now: Instant) -> Instant {
    let sweep = now + SAFETY_SWEEP;
    let Some(due_ms) = next_due_ms else {
        return sweep;
    };
    let wait = u64::try_from(due_ms.saturating_sub(now_ms)).unwrap_or(0);
    sweep.min(now + Duration::from_millis(wait))
}

impl ShardOwnership for DispatchRouting {
    fn owned(&self) -> Option<OwnedShards> {
        let view = self.snapshot(Instant::now())?;
        let scope = view.work_scope()?;
        let mut buckets = scope.buckets.to_vec();
        buckets.sort_unstable();
        buckets.dedup();
        Some(OwnedShards {
            member_id: scope.member_instance_id.to_owned(),
            buckets,
        })
    }

    fn owner_of(&self, bucket: u16) -> Option<String> {
        self.snapshot(Instant::now())?
            .owner_of(bucket)
            .map(|member| member.instance_id.clone())
    }
}

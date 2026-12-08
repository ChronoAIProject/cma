//! Warm Pool v2 startup that never holds process readiness on pool capacity.
//!
//! Startup seeds the lane release records and starts the controllers, then
//! waits a bounded time for the provider's initial cache sync. A cold image
//! pull or a stalled watch only defers capacity; it never delays `/readyz`.
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{watch, Notify};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::ports::{now_ms, PoolControl, PoolStore, PoolWake, ShardOwnership};
use super::reconciler::PoolTargetReconciler;
use super::release_controller::LaneReleaseController;
use super::release_source::ReleaseDesiredSource;
use super::scheduler::ReconcileScheduler;

/// Lane seeding is a two-document idempotent upsert.
pub(crate) const SEED_BUDGET: Duration = Duration::from_millis(250);
/// The provider cache usually syncs well within this; startup stops waiting here.
pub(crate) const INITIAL_SYNC_BUDGET: Duration = Duration::from_millis(1_500);

pub(crate) struct WarmPoolV2Deps {
    pub(crate) store: Arc<dyn PoolStore>,
    pub(crate) control: Arc<dyn PoolControl>,
    pub(crate) source: Arc<dyn ReleaseDesiredSource>,
    pub(crate) wake: Arc<dyn PoolWake>,
    pub(crate) shards: Arc<dyn ShardOwnership>,
    /// The relay lane that post-commit warm pool hints notify on this member.
    pub(crate) pool_lane: Arc<Notify>,
}

/// Whether the provider cache finished its initial sync within the budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InitialSync {
    Synced,
    Deferred,
}

impl InitialSync {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Synced => "synced",
            Self::Deferred => "deferred",
        }
    }
}

pub(crate) struct WarmPoolV2Runtime {
    pub(crate) initial_sync: InitialSync,
    workers: Vec<(&'static str, JoinHandle<()>)>,
}

impl WarmPoolV2Runtime {
    /// Named background workers for the shutdown coordinator.
    pub(crate) fn into_workers(self) -> Vec<(&'static str, JoinHandle<()>)> {
        self.workers
    }
}

/// Start Warm Pool v2 within `SEED_BUDGET + INITIAL_SYNC_BUDGET`.
pub(crate) async fn bootstrap_warm_pools_v2(
    deps: WarmPoolV2Deps,
    stop: watch::Receiver<bool>,
) -> WarmPoolV2Runtime {
    let (seeded, synced) = tokio::join!(
        timeout(SEED_BUDGET, deps.store.seed_lane_releases(now_ms())),
        timeout(
            INITIAL_SYNC_BUDGET,
            deps.control.wait_initial_sync(INITIAL_SYNC_BUDGET),
        ),
    );
    match seeded {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(%error, "warm pool lane seed failed; the lane controller reseeds");
        }
        Err(_) => {
            tracing::warn!(
                "warm pool lane seed exceeded its startup budget; the lane controller reseeds"
            );
        }
    }
    let lane_wake = Arc::new(Notify::new());
    let target_wake = Arc::new(Notify::new());
    let lanes = Arc::new(LaneReleaseController::new(
        deps.store.clone(),
        deps.control.clone(),
        deps.source.clone(),
        deps.wake.clone(),
    ));
    let reconciler = Arc::new(PoolTargetReconciler::new(
        deps.store.clone(),
        deps.control.clone(),
        deps.wake.clone(),
    ));
    let scheduler = Arc::new(ReconcileScheduler::new(
        deps.store.clone(),
        reconciler,
        deps.shards.clone(),
    ));
    let workers = vec![
        (
            "warm_pool_v2_wake_fan_out",
            fan_out(
                deps.pool_lane.clone(),
                [lane_wake.clone(), target_wake.clone()],
                stop.clone(),
            ),
        ),
        (
            "warm_pool_v2_lane_release",
            tokio::spawn(lanes.run(deps.shards.clone(), lane_wake, stop.clone())),
        ),
        (
            "warm_pool_v2_reconciler",
            tokio::spawn(scheduler.run(target_wake, deps.control.changed(), stop)),
        ),
    ];
    let initial_sync = if matches!(synced, Ok(true)) {
        InitialSync::Synced
    } else {
        tracing::warn!("warm pool provider cache is still syncing; readiness does not wait for it");
        InitialSync::Deferred
    };
    metrics::counter!(
        "cma_warm_pool_initial_sync_total",
        "outcome" => initial_sync.label()
    )
    .increment(1);
    WarmPoolV2Runtime {
        initial_sync,
        workers,
    }
}

/// Forward each relay lane wakeup to every controller loop; `notify_one` wakes one waiter.
fn fan_out(
    source: Arc<Notify>,
    targets: [Arc<Notify>; 2],
    mut stop: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        while !*stop.borrow() {
            tokio::select! {
                changed = stop.changed() => if changed.is_err() { break },
                () = source.notified() => {
                    for target in &targets {
                        target.notify_one();
                    }
                }
            }
        }
    })
}

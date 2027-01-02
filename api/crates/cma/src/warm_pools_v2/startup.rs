//! Warm Pool v2 startup that never holds process readiness on pool capacity.
//!
//! Startup seeds the lane release records and starts the controllers, then
//! waits a bounded time for the provider's initial cache sync. A cold image
//! pull or a stalled watch only defers capacity; it never delays `/readyz`.
use std::sync::Arc;
use tokio::sync::{watch, Notify};
use tokio::task::JoinHandle;
use cma_pools::{
    startup::{launch_pool_workers, probe_pool_startup, record_initial_sync},
    startup_policy::LaneSeedOutcome,
};
pub(crate) use cma_pools::{startup::INITIAL_SYNC_BUDGET, startup_policy::InitialSync};
#[cfg(test)]
pub(crate) use cma_pools::startup::SEED_BUDGET;

use super::ports::{now_ms, PoolControl, PoolStore, PoolWake, ShardOwnership};
use super::reconciler::PoolTargetReconciler;
use super::release_controller::LaneReleaseController;
use super::release_source::ReleaseDesiredSource;
use super::scheduler::ReconcileScheduler;

pub(crate) struct WarmPoolV2Deps {
    pub(crate) store: Arc<dyn PoolStore>,
    pub(crate) control: Arc<dyn PoolControl>,
    pub(crate) source: Arc<dyn ReleaseDesiredSource>,
    pub(crate) wake: Arc<dyn PoolWake>,
    pub(crate) shards: Arc<dyn ShardOwnership>,
    /// The relay lane that post-commit warm pool hints notify on this member.
    pub(crate) pool_lane: Arc<Notify>,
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
    let (seeded, initial_sync) = probe_pool_startup(
        deps.store.seed_lane_releases(now_ms()),
        deps.control.wait_initial_sync(INITIAL_SYNC_BUDGET),
    )
    .await;
    match seeded {
        LaneSeedOutcome::Complete => {}
        LaneSeedOutcome::Unavailable(error) => {
            tracing::warn!(%error, "warm pool lane seed failed; the lane controller reseeds");
        }
        LaneSeedOutcome::TimedOut => {
            tracing::warn!(
                "warm pool lane seed exceeded its startup budget; the lane controller reseeds"
            );
        }
    }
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
    let shards = deps.shards;
    let control = deps.control;
    let workers = launch_pool_workers(
        deps.pool_lane,
        stop,
        move |wake, stop| lanes.run(shards, wake, stop),
        move |wake, stop| scheduler.run(wake, control.changed(), stop),
    );
    if initial_sync == InitialSync::Deferred {
        tracing::warn!("warm pool provider cache is still syncing; readiness does not wait for it");
    }
    record_initial_sync(initial_sync);
    WarmPoolV2Runtime {
        initial_sync,
        workers,
    }
}

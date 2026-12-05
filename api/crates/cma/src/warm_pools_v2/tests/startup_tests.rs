//! Table 8.2 #3: readiness never waits for pool capacity, a stalled watch or storage.
use std::sync::Arc;
use std::time::Duration;

use layer2_core::warm_pool::WarmPoolLane;
use tokio::sync::{watch, Notify};
use tokio::time::Instant;

use super::super::startup::{
    bootstrap_warm_pools_v2, InitialSync, WarmPoolV2Deps, INITIAL_SYNC_BUDGET, SEED_BUDGET,
};
use super::fakes::Harness;

/// The `/readyz` budget the bootstrap must stay inside, with headroom.
const READINESS_BUDGET: Duration = Duration::from_millis(1_800);

fn deps(harness: &Harness) -> WarmPoolV2Deps {
    WarmPoolV2Deps {
        store: harness.store.clone(),
        control: harness.control.clone(),
        source: harness.source.clone(),
        wake: harness.wake.clone(),
        shards: harness.shards.clone(),
        pool_lane: Arc::new(Notify::new()),
    }
}

#[test]
fn the_startup_budgets_fit_inside_the_readiness_budget() {
    assert!(SEED_BUDGET + INITIAL_SYNC_BUDGET <= READINESS_BUDGET);
}

#[tokio::test(start_paused = true)]
async fn a_stalled_watch_defers_capacity_without_delaying_readiness() {
    let harness = Harness::new();
    harness.control.state().sync_delay = Some(Duration::from_secs(10));
    let desired = harness.source.release(WarmPoolLane::Agent, 1, 2);
    let (stop_tx, stop) = watch::channel(false);

    let started = Instant::now();
    let runtime = bootstrap_warm_pools_v2(deps(&harness), stop).await;
    assert!(started.elapsed() <= READINESS_BUDGET);
    assert_eq!(runtime.initial_sync, InitialSync::Deferred);
    assert_eq!(harness.store.state().seeds, 1);
    assert_eq!(harness.store.state().lanes.len(), 2);

    // The controllers keep converging in the background.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let candidate = harness.store.lane(WarmPoolLane::Agent).candidate.unwrap();
    assert_eq!(candidate.pool_id, desired.pool_id);

    stop_tx.send_replace(true);
    for (_, worker) in runtime.into_workers() {
        worker.await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_stalled_lane_seed_is_retried_by_the_lane_controller() {
    let harness = Harness::new();
    harness.store.state().seed_delay = Some(Duration::from_secs(10));
    let (stop_tx, stop) = watch::channel(false);

    let started = Instant::now();
    let runtime = bootstrap_warm_pools_v2(deps(&harness), stop).await;
    assert!(started.elapsed() <= READINESS_BUDGET);
    assert_eq!(runtime.initial_sync, InitialSync::Synced);
    assert!(harness.store.state().lanes.is_empty());

    harness.store.state().seed_delay = None;
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(harness.store.state().lanes.len(), 2);

    stop_tx.send_replace(true);
    for (_, worker) in runtime.into_workers() {
        worker.await.unwrap();
    }
}

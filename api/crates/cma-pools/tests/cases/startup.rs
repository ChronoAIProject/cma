use std::{future::ready, sync::Arc, time::Duration};

use cma_pools::{
    startup::{launch_pool_workers, probe_pool_startup, INITIAL_SYNC_BUDGET, SEED_BUDGET},
    startup_policy::{initial_sync_outcome, lane_seed_outcome, InitialSync, LaneSeedOutcome},
};
use tokio::{
    sync::{mpsc, watch, Notify},
    time::{sleep, timeout, Instant},
};

#[test]
fn pool_startup_outcomes_keep_their_exact_labels_and_errors() {
    assert_eq!(initial_sync_outcome(Some(true)).label(), "synced");
    assert_eq!(initial_sync_outcome(Some(false)).label(), "deferred");
    assert_eq!(initial_sync_outcome(None).label(), "deferred");
    assert!(matches!(lane_seed_outcome(Some(Ok::<_, &str>(()))), LaneSeedOutcome::Complete));
    assert!(matches!(lane_seed_outcome(Some(Err("store"))), LaneSeedOutcome::Unavailable("store")));
    assert!(matches!(lane_seed_outcome::<&str>(None), LaneSeedOutcome::TimedOut));
}

#[tokio::test(start_paused = true)]
async fn pool_startup_keeps_independent_probe_deadlines() {
    assert_eq!(SEED_BUDGET, Duration::from_millis(250));
    assert_eq!(INITIAL_SYNC_BUDGET, Duration::from_millis(1_500));
    let started = Instant::now();
    let (seeded, synced) = probe_pool_startup(
        async {
            sleep(Duration::from_secs(10)).await;
            Ok::<_, &str>(())
        },
        ready(true),
    )
    .await;
    assert!(matches!(seeded, LaneSeedOutcome::TimedOut));
    assert_eq!(synced, InitialSync::Synced);
    assert_eq!(started.elapsed(), Duration::from_millis(250));

    let started = Instant::now();
    let (seeded, synced) = probe_pool_startup(ready(Err("store unavailable")), async {
        sleep(Duration::from_secs(10)).await;
        true
    })
    .await;
    assert!(matches!(seeded, LaneSeedOutcome::Unavailable("store unavailable")));
    assert_eq!(synced, InitialSync::Deferred);
    assert_eq!(started.elapsed(), Duration::from_millis(1_500));
}

#[tokio::test(start_paused = true)]
async fn one_commit_wakes_both_pool_workers() {
    let source = Arc::new(Notify::new());
    let (stop_tx, stop) = watch::channel(false);
    let (lane_tx, mut seen) = mpsc::channel(2);
    let target_tx = lane_tx.clone();
    let workers = launch_pool_workers(
        source.clone(),
        stop,
        move |wake, _| async move {
            wake.notified().await;
            lane_tx.send("lane").await.unwrap();
        },
        move |wake, _| async move {
            wake.notified().await;
            target_tx.send("target").await.unwrap();
        },
    );
    let names: Vec<_> = workers.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        ["warm_pool_v2_wake_fan_out", "warm_pool_v2_lane_release", "warm_pool_v2_reconciler"]
    );
    source.notify_one();
    let mut woke = Vec::new();
    for _ in 0..2 {
        woke.push(timeout(Duration::from_secs(1), seen.recv()).await.unwrap().unwrap());
    }
    woke.sort_unstable();
    assert_eq!(woke, ["lane", "target"]);
    stop_tx.send_replace(true);
    for (_, worker) in workers {
        timeout(Duration::from_secs(1), worker).await.unwrap().unwrap();
    }
}

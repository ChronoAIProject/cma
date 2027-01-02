//! Run the two startup probes and relay committed pool changes to both controllers.

use std::{future::Future, sync::Arc, time::Duration};
use tokio::{
    sync::{watch, Notify},
    task::JoinHandle,
    time::timeout,
};

use crate::startup_policy::{initial_sync_outcome, lane_seed_outcome, InitialSync, LaneSeedOutcome};

/// Lane seeding is a two-document idempotent upsert.
pub const SEED_BUDGET: Duration = Duration::from_millis(250);
/// Bound the initial provider-cache wait independently of lane seeding.
pub const INITIAL_SYNC_BUDGET: Duration = Duration::from_millis(1_500);

/// Run the two existing capacity probes with their independent budgets.
// formal: blocked — Await both startup probes with the original independent deadlines. | Tokio timeout and Future | initial_sync_outcome classifies the provider reply and lane_seed_outcome returns the original seed failure. | startup::pool_startup_keeps_independent_probe_deadlines
pub async fn probe_pool_startup<Seed, Sync, E>(
    seed: Seed,
    sync: Sync,
) -> (LaneSeedOutcome<E>, InitialSync)
where
    Seed: Future<Output = Result<(), E>>,
    Sync: Future<Output = bool>,
{
    let (seeded, synced) = tokio::join!(
        timeout(SEED_BUDGET, seed),
        timeout(INITIAL_SYNC_BUDGET, sync),
    );
    (lane_seed_outcome(seeded.ok()), initial_sync_outcome(synced.ok()))
}

/// Spawn one relay, one lane controller and one target controller in that order.
// formal: blocked — Start the original three tasks with separate notifiers and the same stop watch. | Tokio Notify, JoinHandle and watch | The worker cases exercise both wake recipients and join the original handles after the watch stops. | startup::one_commit_wakes_both_pool_workers
pub fn launch_pool_workers<Lane, Target>(
    source: Arc<Notify>,
    stop: watch::Receiver<bool>,
    run_lane: impl FnOnce(Arc<Notify>, watch::Receiver<bool>) -> Lane,
    run_target: impl FnOnce(Arc<Notify>, watch::Receiver<bool>) -> Target,
) -> Vec<(&'static str, JoinHandle<()>)>
where
    Lane: Future<Output = ()> + Send + 'static,
    Target: Future<Output = ()> + Send + 'static,
{
    let lane_wake = Arc::new(Notify::new());
    let target_wake = Arc::new(Notify::new());
    vec![
        (
            "warm_pool_v2_wake_fan_out",
            fan_out(
                source,
                [lane_wake.clone(), target_wake.clone()],
                stop.clone(),
            ),
        ),
        (
            "warm_pool_v2_lane_release",
            tokio::spawn(run_lane(lane_wake, stop.clone())),
        ),
        (
            "warm_pool_v2_reconciler",
            tokio::spawn(run_target(target_wake, stop)),
        ),
    ]
}

/// Preserve the existing outcome label and initial-sync counter.
// formal: core — Pass the verified sync label to the startup counter. | startup_policy::InitialSync::label
pub fn record_initial_sync(initial_sync: InitialSync) {
    metrics::counter!(
        "cma_warm_pool_initial_sync_total",
        "outcome" => initial_sync.label()
    )
    .increment(1);
}

/// Forward each relay lane wakeup to every controller loop; notify_one wakes one waiter.
// formal: blocked — Forward every received wake to both original notifiers until the stop watch closes. | Tokio Notify and watch | The boundary case joins the worker handles after both receive their own wake and the watch is stopped. | startup::one_commit_wakes_both_pool_workers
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

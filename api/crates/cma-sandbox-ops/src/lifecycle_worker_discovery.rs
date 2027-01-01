//! Keep worker discovery in the original wake order.

use std::{future::Future, time::Duration};
use tokio::{
    sync::Notify,
    time::{interval, MissedTickBehavior},
};

use crate::lifecycle_worker_discovery_rules::{discovery_recovery_required, DiscoveryWake};

const DISCOVERY_PERIOD: Duration = Duration::from_secs(3);

// formal: blocked — Tokio's original tick and wake signals precede the current worker read. Recovery runs only for membership wakes and before ordinary discovery. | Tokio Notify, clock and channel | discovery_recovery_required | lifecycle_readiness::worker_discovery_keeps_membership_and_pending_scan_order
pub async fn run_lifecycle_discovery<M, Takeovers, Ordinary>(
    read_worker: impl Fn() -> Option<M>,
    submission: &Notify,
    membership: &Notify,
    mut recover: impl FnMut(M) -> Takeovers,
    mut ordinary: impl FnMut(M) -> Ordinary,
) where
    M: Clone,
    Takeovers: Future<Output = bool>,
    Ordinary: Future<Output = ()>,
{
    let mut clock = interval(DISCOVERY_PERIOD);
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        let wake = tokio::select! {
            _ = membership.notified() => DiscoveryWake::Membership,
            _ = clock.tick() => DiscoveryWake::Timer,
            _ = submission.notified() => DiscoveryWake::Submission,
        };
        let Some(worker) = read_worker() else {
            return;
        };
        if discovery_recovery_required(wake) && !recover(worker.clone()).await {
            return;
        }
        ordinary(worker).await;
    }
}

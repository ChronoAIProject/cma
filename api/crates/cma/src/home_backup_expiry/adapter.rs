//! Bind the Ops expiry scheduler to the existing application supervisor.

use cma_ops::{expiry_supervision, expiry_supervision::ExpirySupervision, ExpiryWorker};
use std::{sync::Arc, time::Duration};

use crate::{
    telemetry::worker::{self, Worker},
    worker_supervision::{self, Activity, Reconciliation},
};

const NAME: &str = "home_backup_expiry";

#[derive(Clone)]
struct ExpiryActivity(Activity);

// formal: no decision — Keep the task set in the original supervisor and delegate run and drain to Ops.
pub(crate) fn spawn_supervised(
    worker: Arc<ExpiryWorker>,
    shutdown: tokio::sync::watch::Receiver<bool>,
    activity: Activity,
) -> tokio::task::JoinHandle<()> {
    let owned = (worker, tokio::task::JoinSet::<()>::new());
    worker_supervision::spawn(
        owned,
        activity,
        shutdown,
        |(worker, tasks), activity, shutdown| {
            Box::pin(expiry_supervision::run(
                worker,
                tasks,
                ExpiryActivity(activity),
                shutdown,
            ))
        },
        |(_, tasks)| Box::pin(expiry_supervision::drain(tasks)),
    )
}

impl ExpirySupervision for ExpiryActivity {
    type Telemetry = Worker;
    type Reconciliation = Reconciliation;

    // formal: no decision — Start the original worker telemetry for the scheduling attempt.
    fn start_telemetry(&self) -> Self::Telemetry {
        Worker::start(NAME)
    }

    // formal: no decision — Forward the heartbeat to the original telemetry guard.
    fn heartbeat(&self, telemetry: &Self::Telemetry) {
        telemetry.heartbeat();
    }

    // formal: no decision — Forward the selected wait duration and phase to the original activity.
    fn waiting(&self, interval: Duration, phase: &'static str) {
        self.0.waiting(interval, phase);
    }

    // formal: no decision — Mark the same original activity scheduled.
    fn scheduled(&self) {
        self.0.scheduled();
    }

    // formal: no decision — Return the original activity guard to the child.
    fn reconciliation(&self) -> Self::Reconciliation {
        self.0.reconciliation()
    }

    // formal: no decision — Publish the selected phase and outcome under the original worker name.
    fn completed(&self, phase: &'static str, outcome: &'static str) {
        worker::completed(NAME, phase, outcome);
    }

    // formal: no decision — Log the selected warning.
    fn warn(&self, message: &'static str) {
        tracing::warn!("{message}");
    }
}

#[cfg(test)]
#[path = "test_store.rs"]
mod fixture;

#[cfg(test)]
mod tests {
    use super::*;

    use fixture::Fixture;

    #[tokio::test]
    async fn disabled_supervision_heartbeats_and_shuts_down_without_store_work() {
        let fixture = Arc::new(Fixture);
        let worker = ExpiryWorker::for_registered_worker(
            false,
            fixture.clone(),
            None,
            None,
            "expiry-fixture",
            uuid::Uuid::from_u128(1),
        )
        .unwrap();
        let activity = crate::worker_supervision::Activity::new("home_backup_expiry", false);
        let (shutdown, signal) = tokio::sync::watch::channel(false);
        let task = spawn_supervised(worker, signal, activity);
        tokio::time::sleep(Duration::from_millis(5)).await;
        shutdown.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
    }
}

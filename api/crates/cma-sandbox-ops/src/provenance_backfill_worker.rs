//! Launch provenance capture after startup, with the application's budgeted port.

use std::time::Duration;

use tokio::{sync::watch, task::JoinHandle};

use crate::{
    provenance_backfill::{run, ProvenanceBackfill},
    provenance_backfill_rules::{provenance_worker_timing, ProvenanceWorkerTiming},
};

// formal: blocked — The Tokio clock and biased shutdown select execute the proved provenance_worker_timing before opening the existing budgeted port. | provenance_backfill::worker_launch_keeps_startup_clear_and_cancels_io
pub fn spawn<P>(
    shutdown: watch::Receiver<bool>,
    prepare: impl FnOnce(ProvenanceWorkerTiming) -> (P, String) + Send + 'static,
) -> JoinHandle<()>
where
    P: ProvenanceBackfill + 'static,
{
    let timing = provenance_worker_timing();
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = cma_auth::shutdown::signalled(shutdown.clone()) => (),
            _ = async {
                tokio::time::sleep(Duration::from_secs(timing.startup_delay_seconds)).await;
                let (backfill, worker) = prepare(timing);
                run(&backfill, &worker, &shutdown).await;
            } => (),
        }
    })
}

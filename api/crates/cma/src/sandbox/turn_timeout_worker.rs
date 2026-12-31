//! Bind retained turn timeout scheduling to the application worker and indexed Store.
use std::{sync::Arc, time::Duration};

use cma_sandbox_ops::worker::turn_timeout_sweep::TurnTimeoutSweep;
use layer2_core::{agent_ownership::OwnershipCoordinator, sandbox::store::SandboxStoreError};
use tokio::{sync::watch, task::JoinHandle, time::MissedTickBehavior};

use crate::{
    background::{self, BackgroundWork},
    store::{turn_timeouts::discovery, MongoSandboxStore},
    worker_supervision::{self, Activity},
};

const NAME: &str = "agent_turn_timeout";
const INTERVAL: Duration = Duration::from_secs(2);
const SWEEP_BUDGET: Duration = Duration::from_secs(5);

pub(super) struct Worker {
    store: Arc<MongoSandboxStore>,
    ownership: Option<Arc<OwnershipCoordinator>>,
    sweep: TurnTimeoutSweep,
    work: BackgroundWork,
}

impl Worker {
    // formal: blocked — Build the existing application BackgroundWork registration. | BackgroundWork | turn_policy_terminal_is_atomic_and_replays_after_restart
    pub(super) fn new(
        store: Arc<MongoSandboxStore>,
        ownership: Option<Arc<OwnershipCoordinator>>,
    ) -> Self {
        Self {
            store,
            ownership,
            sweep: TurnTimeoutSweep::default(),
            work: BackgroundWork::new(background::shared(), NAME, SWEEP_BUDGET, INTERVAL),
        }
    }

    // formal: blocked — Drive the original Tokio ticker and activity registration, then run the retained sweep. | worker_supervision and tokio::time::interval | turn_policy_terminal_is_atomic_and_replays_after_restart
    pub(super) fn spawn(
        self,
        shutdown: watch::Receiver<bool>,
        activity: Activity,
    ) -> JoinHandle<()> {
        worker_supervision::spawn(
            self,
            activity,
            shutdown,
            |worker, activity, mut shutdown| {
                Box::pin(async move {
                    let mut ticker = tokio::time::interval(INTERVAL);
                    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    loop {
                        activity.waiting(INTERVAL + SWEEP_BUDGET, "turn_policy_scan");
                        tokio::select! {
                            _ = shutdown.changed() => break,
                            _ = ticker.tick() => {
                                activity.scheduled();
                                let _scan = activity.reconciliation();
                                let work = worker.work.clone();
                                if work.run_resumable(|| worker.sweep()).await.is_err() {
                                    metrics::counter!("cma_turn_policy_reconciliation_total", "outcome" => "scan_unavailable").increment(1);
                                }
                            }
                        }
                    }
                })
            },
            |_| Box::pin(async {}),
        )
    }

    // formal: blocked — Read the indexed page on the original clock sample and pass it to the Ops cursor driver. | MongoDB and BSON UTC clock | cma_sandbox_ops::worker::turn_timeout_sweep::TurnTimeoutSweep::run | turn_policy_terminal_is_atomic_and_replays_after_restart
    async fn sweep(&mut self) -> Result<bool, SandboxStoreError> {
        let now = mongodb::bson::DateTime::now().timestamp_millis();
        let rows = discovery::page(&self.store, self.sweep.after(), now).await?;
        Ok(self
            .sweep
            .run(
                self.store.as_ref(),
                self.ownership.as_deref(),
                rows,
                discovery::PAGE_SIZE as usize,
                now,
            )
            .await)
    }
}

#[cfg(test)]
pub(crate) use cma_sandbox_ops::worker::turn_timeout_sweep::settle_candidate;

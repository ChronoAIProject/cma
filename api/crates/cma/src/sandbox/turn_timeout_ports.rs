//! Bind retained turn timeout scheduling to the application worker and indexed Store.
use std::{sync::Arc, time::Duration};

use cma_sandbox_ops::worker::{
    turn_timeout_dispatch::{report_scan, run_ticks},
    turn_timeout_rules::turn_timeout_schedule,
    turn_timeout_sweep::TurnTimeoutSweep,
};
use layer2_core::{agent_ownership::OwnershipCoordinator, sandbox::store::SandboxStoreError};
use tokio::{sync::watch, task::JoinHandle};

use crate::{
    background::{self, BackgroundWork},
    store::{turn_timeouts::discovery, MongoSandboxStore},
    worker_supervision::{self, Activity},
};

const NAME: &str = "agent_turn_timeout";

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
        let schedule = turn_timeout_schedule();
        Self {
            store,
            ownership,
            sweep: TurnTimeoutSweep::default(),
            work: BackgroundWork::new(
                background::shared(),
                NAME,
                Duration::from_secs(schedule.sweep_budget_secs),
                Duration::from_secs(schedule.interval_secs),
            ),
        }
    }

    // formal: blocked — Bind the original supervision and budget and scope the scan to its activity guard. | worker_supervision and BackgroundWork | cma_sandbox_ops::worker::turn_timeout_dispatch::run_ticks | turn_policy_terminal_is_atomic_and_replays_after_restart
    pub(super) fn spawn(
        self,
        shutdown: watch::Receiver<bool>,
        activity: Activity,
    ) -> JoinHandle<()> {
        worker_supervision::spawn(
            self,
            activity,
            shutdown,
            |worker, activity, shutdown| {
                let waiting = activity.clone();
                Box::pin(run_ticks(
                    worker,
                    shutdown,
                    move |delay| waiting.waiting(delay, "turn_policy_scan"),
                    move |worker| {
                        let activity = activity.clone();
                        Box::pin(async move {
                            activity.scheduled();
                            let _scan = activity.reconciliation();
                            let work = worker.work.clone();
                            report_scan(work.run_resumable(|| worker.sweep())).await;
                        })
                    },
                ))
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

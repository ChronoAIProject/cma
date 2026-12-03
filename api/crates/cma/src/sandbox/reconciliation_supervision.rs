//! Keep runtime-recovery scheduling observable while one owned batch runs.
use super::SandboxReconciler;
use std::{sync::Arc, time::Duration, time::SystemTime};
use tokio::{
    sync::watch,
    task::{JoinHandle, JoinSet},
    time::{Instant, MissedTickBehavior},
};

const RECONCILIATION_INTERVAL: Duration = Duration::from_secs(15);
const SCHEDULING_INTERVAL: Duration = Duration::from_secs(1);
const STARTUP_PLACEMENT_WINDOW: Duration = Duration::from_secs(10);

impl SandboxReconciler {
    pub(crate) fn spawn_supervised(
        mut self,
        shutdown: watch::Receiver<bool>,
        activity: crate::worker_supervision::Activity,
    ) -> JoinHandle<()> {
        let startup_work = self.startup_work.take();
        let startup_deadline = Instant::now() + STARTUP_PLACEMENT_WINDOW;
        crate::worker_supervision::spawn(
            (Arc::new(self), JoinSet::new(), startup_work),
            activity,
            shutdown,
            move |(reconciler, tasks, startup_work), activity, mut shutdown| {
                Box::pin(async move {
                    let telemetry =
                        crate::telemetry::worker::Worker::start("sandbox_reconciliation");
                    let mut scheduling = tokio::time::interval(SCHEDULING_INTERVAL);
                    let mut batches = tokio::time::interval(RECONCILIATION_INTERVAL);
                    scheduling.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    batches.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    loop {
                        activity.waiting(
                            SCHEDULING_INTERVAL,
                            if tasks.is_empty() {
                                "idle_scan"
                            } else {
                                "reconciliation"
                            },
                        );
                        telemetry.heartbeat();
                        telemetry.queue(0, tasks.len());
                        if *shutdown.borrow() {
                            break;
                        }
                        if Instant::now() >= startup_deadline {
                            drop(startup_work.take());
                        }
                        // An unplaced member cannot start a reconciliation batch.
                        // Recheck on the supervision tick while startup admission is held.
                        let waiting_for_placement = startup_work.is_some()
                            && reconciler.routing.is_some()
                            && reconciler.current_placement().is_none();
                        tokio::select! {
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() { break; }
                            }
                            result = tasks.join_next(), if !tasks.is_empty() => {
                                let outcome = match result {
                                    Some(Ok(Ok(_))) => "ok",
                                    Some(Ok(Err(error))) => {
                                        tracing::error!(%error, "sandbox runtime reconciliation failed");
                                        "error"
                                    }
                                    Some(Err(error)) => {
                                        tracing::error!(%error, "sandbox runtime reconciliation child terminated");
                                        "terminated"
                                    }
                                    None => continue,
                                };
                                crate::telemetry::worker::completed("sandbox_reconciliation", "reconciliation", outcome);
                            }
                            _ = scheduling.tick() => {}
                            _ = async {
                                if startup_work.is_none() {
                                    if reconciler.resume_background {
                                        tokio::time::sleep_until(reconciler.background_work.next_run_at()).await;
                                    } else {
                                        batches.tick().await;
                                    }
                                }
                            }, if !waiting_for_placement && (!reconciler.resume_background || tasks.is_empty()) => {
                                if tasks.is_empty() {
                                    // Bind a fresh view to the initial attempt before spending its slot.
                                    let startup_placement = startup_work.as_ref()
                                        .and_then(|_| reconciler.current_placement());
                                    if startup_work.is_some() {
                                        if reconciler.routing.is_some() && startup_placement.is_none() {
                                            continue;
                                        }
                                        batches.reset();
                                    }
                                    let reconciler = Arc::clone(reconciler);
                                    let activity = activity.clone();
                                    let child_shutdown = shutdown.clone();
                                    // The owned child returns the reservation when
                                    // its one attempt ends, even after supervisor restart.
                                    let work = startup_work.take()
                                        .unwrap_or_else(|| reconciler.background_work.clone());
                                    tasks.spawn(async move {
                                        let _phase = activity.reconciliation();
                                        // The owned child runs outside the cancellable wait.
                                        // Busy/yield/backoff timing comes from BackgroundWork;
                                        // shutdown still drains its bounded durable operation.
                                        work.run_resumable(|| {
                                            reconciler.run_due_supervised(SystemTime::now(), &child_shutdown, startup_placement)
                                        }).await
                                    });
                                }
                            }
                        }
                        activity.scheduled();
                    }
                })
            },
            |(_, tasks, _)| {
                Box::pin(async move {
                    // The existing coordinator bounds total shutdown. Scheduling
                    // recovery never cancels an effectful reconciliation batch.
                    while tasks.join_next().await.is_some() {}
                })
            },
        )
    }
}

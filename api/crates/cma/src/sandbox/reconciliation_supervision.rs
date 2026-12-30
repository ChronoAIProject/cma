//! Keep runtime-recovery scheduling observable while one owned batch runs.
use super::{
    direct_update::{DirectTaskResult, DirectUpdateQueue, MAX_CONCURRENT_DIRECT_UPDATES},
    SandboxReconciler,
};
use crate::background::BackgroundWork;
use layer2_core::sandbox::store::SandboxStoreError;
use std::{sync::Arc, time::Duration, time::SystemTime};
use tokio::{
    sync::watch,
    task::{JoinHandle, JoinSet},
    time::{Instant, MissedTickBehavior},
};

const RECONCILIATION_INTERVAL: Duration = Duration::from_secs(15);
const SCHEDULING_INTERVAL: Duration = Duration::from_secs(1);
const STARTUP_PLACEMENT_WINDOW: Duration = Duration::from_secs(10);

#[derive(Default)]
struct StartupAdmission {
    reservation: Option<BackgroundWork>,
}

enum BatchOutcome {
    Finished(Result<Option<bool>, SandboxStoreError>),
    StartupPlacementLost,
}

struct SupervisionState {
    reconciler: Arc<SandboxReconciler>,
    tasks: JoinSet<BatchOutcome>,
    startup_work: Option<StartupAdmission>,
    direct_updates: DirectUpdateQueue,
    direct_tasks: JoinSet<DirectTaskResult>,
    last_placement_revision: Option<u64>,
}

impl SandboxReconciler {
    pub(crate) fn spawn_supervised(
        mut self,
        shutdown: watch::Receiver<bool>,
        activity: crate::worker_supervision::Activity,
    ) -> JoinHandle<()> {
        let startup_work = self
            .startup_work
            .take()
            .map(|reservation| StartupAdmission {
                reservation: Some(reservation),
            });
        let startup_deadline = Instant::now() + STARTUP_PLACEMENT_WINDOW;
        let state = SupervisionState {
            reconciler: Arc::new(self),
            tasks: JoinSet::new(),
            startup_work,
            direct_updates: DirectUpdateQueue::default(),
            direct_tasks: JoinSet::new(),
            last_placement_revision: None,
        };
        crate::worker_supervision::spawn(
            state,
            activity,
            shutdown,
            move |state, activity, mut shutdown| {
                Box::pin(async move {
                    let telemetry =
                        crate::telemetry::worker::Worker::start("sandbox_reconciliation");
                    let mut scheduling = tokio::time::interval(SCHEDULING_INTERVAL);
                    let mut batches = tokio::time::interval(RECONCILIATION_INTERVAL);
                    scheduling.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    batches.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    let SupervisionState {
                        reconciler,
                        tasks,
                        startup_work,
                        direct_updates,
                        direct_tasks,
                        last_placement_revision,
                    } = state;
                    let direct_wake = reconciler.runtime_update_handoff.wake();
                    loop {
                        activity.waiting(
                            SCHEDULING_INTERVAL,
                            if tasks.is_empty() && direct_tasks.is_empty() {
                                "idle_scan"
                            } else {
                                "reconciliation"
                            },
                        );
                        telemetry.heartbeat();
                        telemetry.queue(0, tasks.len() + direct_tasks.len());
                        if *shutdown.borrow() {
                            break;
                        }
                        if let Some(startup) = startup_work
                            .as_mut()
                            .filter(|_| Instant::now() >= startup_deadline)
                        {
                            drop(startup.reservation.take());
                        }
                        let current_rev = reconciler
                            .current_placement()
                            .map(|view| view.placement_revision());
                        if current_rev.is_some() && current_rev != *last_placement_revision {
                            *last_placement_revision = current_rev;
                            reconciler.wake.notify_one();
                        }
                        direct_updates.ingest(
                            reconciler.runtime_update_handoff.drain().into_iter().map(
                                |hint: crate::agent_manager::relay::RuntimeUpdateAdmissionHint| {
                                    (hint.sandbox_id, hint.request_id)
                                },
                            ),
                            Instant::now(),
                        );
                        while direct_tasks.len() < MAX_CONCURRENT_DIRECT_UPDATES {
                            let Some(mut entry) = direct_updates.pop_ready(Instant::now()) else {
                                break;
                            };
                            let reconciler = Arc::clone(reconciler);
                            direct_tasks.spawn(async move {
                                let outcome = reconciler
                                    .attempt_direct_runtime_update(
                                        &mut entry,
                                        SystemTime::now(),
                                        Instant::now(),
                                    )
                                    .await;
                                DirectTaskResult { entry, outcome }
                            });
                        }
                        let next_direct_due = direct_updates.next_wakeup();
                        // An unplaced member cannot start a reconciliation batch.
                        // Recheck on the supervision tick while startup admission is held.
                        let waiting_for_placement = startup_work.is_some()
                            && reconciler.routing.is_some()
                            && reconciler.current_placement().is_none();
                        tokio::select! {
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() { break; }
                            }
                            _ = direct_wake.notified() => {}
                            result = direct_tasks.join_next(), if !direct_tasks.is_empty() => {
                                match result {
                                    Some(Ok(finished)) => direct_updates.finish(finished),
                                    Some(Err(error)) => {
                                        tracing::error!(%error, "runtime update direct admission task terminated");
                                    }
                                    None => {}
                                }
                            }
                            _ = async {
                                if let Some(at) = next_direct_due {
                                    tokio::time::sleep_until(at).await;
                                }
                            }, if next_direct_due.is_some() => {}
                            result = tasks.join_next(), if !tasks.is_empty() => {
                                let outcome = match result {
                                    Some(Ok(BatchOutcome::StartupPlacementLost)) => {
                                        *startup_work = Some(StartupAdmission::default());
                                        continue;
                                    }
                                    Some(Ok(BatchOutcome::Finished(Ok(_)))) => "ok",
                                    Some(Ok(BatchOutcome::Finished(Err(error)))) => {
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
                                    if startup_work.is_some() {
                                        batches.reset();
                                    }
                                    spawn_batch(
                                        reconciler,
                                        tasks,
                                        &activity,
                                        &shutdown,
                                        startup_work.take(),
                                    );
                                }
                            }
                            _ = reconciler.wake.notified(), if startup_work.is_none() && !waiting_for_placement && tasks.is_empty() => {
                                let unplaced = reconciler.routing.is_some()
                                    && reconciler.current_placement().is_none();
                                if !unplaced && reconciler.background_work.wake_idle() {
                                    // Drain any wake permit stored during an idle burst before
                                    // the sweep starts; wakes arriving mid-sweep stay queued.
                                    let _ = futures_util::FutureExt::now_or_never(
                                        reconciler.wake.notified(),
                                    );
                                    batches.reset();
                                    spawn_batch(reconciler, tasks, &activity, &shutdown, None);
                                }
                            }
                        }
                        activity.scheduled();
                    }
                })
            },
            |state| {
                Box::pin(async move {
                    // The existing coordinator bounds total shutdown. Scheduling
                    // recovery never cancels an effectful reconciliation batch.
                    let drain = async {
                        while state.tasks.join_next().await.is_some() {}
                        while state.direct_tasks.join_next().await.is_some() {}
                    };
                    if tokio::time::timeout(Duration::from_secs(3), drain)
                        .await
                        .is_err()
                    {
                        state.tasks.shutdown().await;
                        state.direct_tasks.shutdown().await;
                    }
                })
            },
        )
    }

    async fn run_first_batch(
        &self,
        startup: StartupAdmission,
        mut shutdown: watch::Receiver<bool>,
    ) -> BatchOutcome {
        if *shutdown.borrow() {
            return BatchOutcome::Finished(Ok(None));
        }
        let (work, permit) = match startup.reservation {
            Some(work) => (work, None),
            None => {
                let permit = tokio::select! {
                    biased;
                    _ = shutdown.changed() => return BatchOutcome::Finished(Ok(None)),
                    _ = self.wait_for_placement_loss(), if self.routing.is_some() => {
                        return BatchOutcome::StartupPlacementLost;
                    }
                    permit = self.background_work.acquire_startup_permit() => permit,
                };
                (self.background_work.clone(), Some(permit))
            }
        };
        let placement = self.current_placement();
        if self.routing.is_some() && placement.is_none() {
            return BatchOutcome::StartupPlacementLost;
        }
        BatchOutcome::Finished(
            work.run_resumable_with_permit(permit, || {
                Box::pin(self.run_due_supervised(SystemTime::now(), &shutdown, placement))
            })
            .await,
        )
    }

    async fn wait_for_placement_loss(&self) {
        let mut checks = tokio::time::interval(SCHEDULING_INTERVAL);
        checks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            checks.tick().await;
            if self.current_placement().is_none() {
                return;
            }
        }
    }
}

fn spawn_batch(
    reconciler: &Arc<SandboxReconciler>,
    tasks: &mut JoinSet<BatchOutcome>,
    activity: &crate::worker_supervision::Activity,
    shutdown: &watch::Receiver<bool>,
    startup: Option<StartupAdmission>,
) {
    let reconciler = Arc::clone(reconciler);
    let activity = activity.clone();
    let child_shutdown = shutdown.clone();
    tasks.spawn(async move {
        let _phase = activity.reconciliation();
        // The owned child runs outside the cancellable wait.
        // Busy/yield/backoff timing comes from BackgroundWork;
        // shutdown still drains its bounded durable operation.
        if let Some(startup) = startup {
            Box::pin(reconciler.run_first_batch(startup, child_shutdown)).await
        } else {
            BatchOutcome::Finished(
                reconciler
                    .background_work
                    .run_resumable(|| {
                        Box::pin(reconciler.run_due_supervised(
                            SystemTime::now(),
                            &child_shutdown,
                            None,
                        ))
                    })
                    .await,
            )
        }
    });
}

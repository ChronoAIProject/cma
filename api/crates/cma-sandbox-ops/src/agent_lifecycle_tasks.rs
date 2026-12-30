//! Bounded local task custody; durable claims remain authoritative after cancellation.
use crate::lifecycle_admission_rules::{lifecycle_drain_result, lifecycle_task_capacity};
use std::{future::Future, sync::Arc, sync::Mutex, time::Duration};
use tokio::{sync::watch, task::JoinSet};

#[derive(Clone)]
pub struct TaskScope(Arc<State>);

struct State {
    tasks: Mutex<Option<JoinSet<()>>>,
    completed: watch::Sender<bool>,
    capacity: usize,
}

#[derive(Debug, thiserror::Error)]
#[error("lifecycle tasks have not completed cancellation before the drain deadline")]
pub struct DrainTimeout;

impl TaskScope {
    // formal: no decision — Construct an empty open task set and its completion channel
    pub fn new(capacity: usize) -> Self {
        Self(Arc::new(State {
            tasks: Mutex::new(Some(JoinSet::new())),
            completed: watch::channel(false).0,
            capacity,
        }))
    }

    // formal: blocked — The mutex is read to project whether the JoinSet is still present; the drain_closes_admission_joins_workers_and_is_repeatable client pins both states | lifecycle_tasks::drain_closes_admission_joins_workers_and_is_repeatable
    pub fn is_closed(&self) -> bool {
        self.0.tasks.lock().unwrap().is_none()
    }

    /// Admission and closure share one short lock, never held across IO.
    // formal: blocked — JoinSet reaps completed handles under its mutex before lifecycle_task_capacity qualifies the observed live count | lifecycle_tasks::two_hundred_callers_share_one_bounded_task_set
    pub fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) -> bool {
        let mut state = self.0.tasks.lock().unwrap();
        let Some(tasks) = state.as_mut() else {
            return false;
        };
        while let Some(result) = tasks.try_join_next() {
            report(result);
        }
        if !lifecycle_task_capacity(tasks.len(), self.0.capacity) {
            return false;
        }
        tasks.spawn(task);
        true
    }

    // formal: blocked — Mutex::take transfers the JoinSet once; Tokio aborts, joins, then publishes the completion signal consumed by lifecycle_drain_result | lifecycle_tasks::drain_joins_in_flight_blocking_work_after_closing_admission
    pub fn close(&self) {
        let tasks = self.0.tasks.lock().unwrap().take();
        if let Some(mut tasks) = tasks {
            tracing::info!(tasks = tasks.len(), "closing lifecycle task admission");
            tasks.abort_all();
            let signal = self.0.completed.clone();
            // This supervisor owns only joins. A cancelled drain caller or a
            // timeout must not lose custody and let a later drain report success
            // while an uncooperative task is still executing.
            tokio::spawn(async move {
                while let Some(result) = tasks.join_next().await {
                    report(result);
                }
                signal.send_replace(true);
                tracing::info!("lifecycle tasks finished local cancellation");
            });
        }
    }

    // formal: blocked — The watch and Tokio timeout supply completion to lifecycle_drain_result | lifecycle_tasks::timed_out_drain_retains_joins_until_uncooperative_worker_exits
    pub async fn drain(&self, limit: Duration) -> Result<(), DrainTimeout> {
        let mut completed = self.0.completed.subscribe();
        self.close();
        let observed = tokio::time::timeout(limit, completed.wait_for(|done| *done))
            .await
            .ok()
            .and_then(Result::ok)
            .map(|done| *done);
        let finished = lifecycle_drain_result(observed);
        if finished {
            Ok(())
        } else {
            tracing::warn!("lifecycle drain incomplete; durable claims remain retained");
            Err(DrainTimeout)
        }
    }
}

// formal: blocked — Tokio JoinError provides the cancellation tag to tracing | lifecycle_tasks::completed_and_panicking_tasks_release_capacity
fn report(result: Result<(), tokio::task::JoinError>) {
    if let Err(error) = result {
        if !error.is_cancelled() {
            tracing::error!(%error, "tracked lifecycle task failed");
        }
    }
}

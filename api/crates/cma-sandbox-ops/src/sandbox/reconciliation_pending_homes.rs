//! Every replica checks one bounded receipt page about once every five minutes.
use crate::operation_rules::pending_home_budget_seconds;
use std::{
    fmt::Display,
    sync::Mutex,
    time::{Duration, SystemTime},
};

#[derive(Debug, Default)]
pub struct PendingHomesPage<Cursor> {
    pub scanned: u64,
    pub released: u64,
    pub missing_launches: u64,
    pub next: Option<Cursor>,
}

#[async_trait::async_trait]
pub trait PendingHomesSweep<Cursor: Send>: Send + Sync {
    type Error: Display;

    async fn sweep_pending_homes(
        &self,
        after: Option<Cursor>,
        progress: &Mutex<Option<Cursor>>,
    ) -> Result<PendingHomesPage<Cursor>, Self::Error>;
}

#[derive(Default)]
pub struct PendingHomesSchedule<Cursor> {
    last: Option<SystemTime>,
    after: Mutex<Option<Cursor>>,
}
impl<Cursor: Clone + Send> PendingHomesSchedule<Cursor> {
    // formal: blocked — Clock, lock and awaited sweep. pending_home_budget_seconds supplies the cadence and timeout. | pending_homes::cancellation_retains_candidate_progress_and_a_later_page_can_repair
    pub async fn run<Error: Display>(
        &mut self,
        sweep: &dyn PendingHomesSweep<Cursor, Error = Error>,
        now: SystemTime,
    ) {
        let elapsed = self
            .last
            .and_then(|at| now.duration_since(at).ok())
            .map(|elapsed| elapsed.as_secs());
        let Some(budget_seconds) = pending_home_budget_seconds(elapsed) else {
            return;
        };
        // Reserve the interval before I/O, including cancellation or failure.
        self.last = Some(now);
        let after = self
            .after
            .lock()
            .expect("pending home cursor poisoned")
            .clone();
        match tokio::time::timeout(
            Duration::from_secs(budget_seconds),
            sweep.sweep_pending_homes(after, &self.after),
        )
        .await
        {
            Ok(Ok(report)) => {
                *self.after.lock().expect("pending home cursor poisoned") = report.next;
                tracing::info!(target: "cma::admission", event = "pending_launch_homes_sweep",
                    scanned = report.scanned, released = report.released,
                    missing_launches = report.missing_launches,
                    "pending Launch home reconciliation page completed");
            }
            Ok(Err(error)) => {
                tracing::warn!(target: "cma::admission", event = "pending_launch_homes_sweep_failed",
                error = %error, "pending Launch home reconciliation is unavailable")
            }
            Err(_) => {
                tracing::warn!(target: "cma::admission", event = "pending_launch_homes_sweep_failed",
                reason = "deadline", "pending Launch home reconciliation opportunity expired")
            }
        }
    }
}

//! Definitions that move to `cma-pools`.

use super::*;

pub(super) const WATCH_INTERVAL: Duration = Duration::from_secs(1);

pub(super) const LOOP_GRACE: Duration = Duration::from_secs(5);

impl State {
    pub(super) fn update(
        &mut self,
        status: &'static str,
        phase: &'static str,
        waiting: &'static str,
        wake: Option<Instant>,
    ) {
        if self.status != status {
            tracing::info!(
                worker = self.name,
                status,
                "worker supervision state changed"
            );
        }
        self.status = status;
        metrics::gauge!("cma_worker_execution_available", "worker" => self.name)
            .set(f64::from(status == "running"));
        if self.phase != phase || self.waiting != waiting {
            self.phase = phase;
            self.phase_started = Instant::now();
        }
        self.waiting = waiting;
        self.expected_wake = wake;
    }
}

#[derive(Serialize)]
pub(crate) struct Snapshot {
    pub(crate) worker: &'static str,
    pub(crate) required: bool,
    pub(crate) state: &'static str,
    pub(super) phase: &'static str,
    pub(super) phase_age_ms: u128,
    pub(super) activity_age_ms: Option<u128>,
    pub(super) expected_wake_in_ms: Option<u128>,
    pub(super) waiting: &'static str,
    pub(super) discovery_age_ms: Option<u128>,
    pub(super) reconciliation_age_ms: Option<u128>,
}

impl Snapshot {
    pub(crate) fn available(&self) -> bool {
        !self.required || self.state == "running"
    }
}

pub(crate) struct Reconciliation(pub(super) Activity);

impl Drop for Reconciliation {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().reconciliation_started = None;
    }
}

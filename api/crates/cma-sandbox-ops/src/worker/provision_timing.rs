//! Timings expose fixed phases and durations without request or credential data.
use std::time::Instant;

pub struct ProvisionTiming(Instant);

#[allow(clippy::new_without_default)]
impl ProvisionTiming {
    // formal: blocked — Instant clock sampling initializes provision telemetry | telemetry_reports_completed_phase_and_item_count
    pub fn new() -> Self {
        Self(Instant::now())
    }

    // formal: blocked — System clock duration conversion and tracing of the supplied phase | telemetry_reports_completed_phase_and_item_count
    pub fn completed(&mut self, phase: &'static str) {
        let now = Instant::now();
        tracing::info!(target: "cma::sandbox::worker::provision_timing",
            phase,
            elapsed_ms = now.duration_since(self.0).as_millis(),
            "Sandbox provision phase completed"
        );
        self.0 = now;
    }
}

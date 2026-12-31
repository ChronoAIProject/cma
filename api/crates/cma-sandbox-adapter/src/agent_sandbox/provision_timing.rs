//! Provision timings contain only fixed stage labels and elapsed durations.
use std::time::Instant;

pub struct ProvisionTiming(Instant);

#[allow(clippy::new_without_default)] // Starting a clock is explicit.
impl ProvisionTiming {
    // formal: no decision — Read the starting monotonic instant.
    pub fn new() -> Self {
        Self(Instant::now())
    }

    // formal: no decision — Log elapsed time and record the next monotonic baseline.
    pub fn completed(&mut self, phase: &'static str) {
        let now = Instant::now();
        tracing::info!(
            target: "layer3_adapter::agent_sandbox::provision_timing",
            phase,
            elapsed_ms = now.duration_since(self.0).as_millis(),
            "Native provision phase completed"
        );
        self.0 = now;
    }
}

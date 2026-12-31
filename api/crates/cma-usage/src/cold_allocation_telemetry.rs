//! Aggregate phase clocks only; no eager driver callback or customer identities.
use crate::cold_allocation_clock::logged_micros;
use std::time::{Duration, Instant};

pub struct ColdAllocationPhases {
    started: Instant,
    pub cache_precheck: Duration,
    pub raw: Duration,
    pub projection: Duration,
    pub cache_write: Duration,
    pub groups: usize,
    pub events: usize,
    pub outcome: &'static str,
}

impl Default for ColdAllocationPhases {
    // formal: no decision — Sample the clock and initialize the original phase fields.
    fn default() -> Self {
        Self {
            started: Instant::now(),
            cache_precheck: Duration::ZERO,
            raw: Duration::ZERO,
            projection: Duration::ZERO,
            cache_write: Duration::ZERO,
            groups: 0,
            events: 0,
            outcome: "incomplete",
        }
    }
}

impl Drop for ColdAllocationPhases {
    // formal: blocked — Read the process clock and publish through tracing using the verified microsecond projection. | logged_micros
    fn drop(&mut self) {
        tracing::info!(
            target: "cma::store::sandbox_usage_rollups::cold_range::telemetry",
            event = "usage_allocation_cold_range",
            outcome = self.outcome,
            groups = self.groups,
            events = self.events,
            cache_precheck_us = logged_micros(self.cache_precheck.as_micros()),
            raw_validation_us = logged_micros(self.raw.as_micros()),
            projection_us = logged_micros(self.projection.as_micros()),
            cache_write_us = logged_micros(self.cache_write.as_micros()),
            elapsed_us = logged_micros(self.started.elapsed().as_micros()),
            "Cold allocation range preparation"
        );
    }
}

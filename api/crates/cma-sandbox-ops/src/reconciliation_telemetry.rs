//! Fixed categories only: never attach Sandbox IDs, errors or caller spans.
use std::time::Duration;
use tokio::time::Instant;

use crate::reconciliation_telemetry_rules::{
    attempt_items, duration_parts, next_attempt, phase_at, phase_progress, phase_slot,
    recorded_sample, scope_sample, sweep_completed, telemetry_counter, telemetry_millis, Sample,
    Scope, PHASE_COUNT,
};
pub use crate::rules::Phase;

pub struct Telemetry {
    started: Instant,
    attempts: u64,
    items: u64,
}

impl Default for Telemetry {
    // formal: blocked — Tokio Instant sampling and fixed zero counters initialize telemetry | telemetry_reports_completed_phase_and_item_count
    fn default() -> Self {
        Self {
            started: Instant::now(),
            attempts: 0,
            items: 0,
        }
    }
}

impl Telemetry {
    // formal: blocked — Sample Tokio Instant and trace the start selected by next_attempt. | Tokio Instant and tracing | next_attempt gives the exact count and first-attempt gate; counter_value preserves integer overflow behavior. | reconciliation_telemetry_cases::starts_once_and_completes_only_on_exact_reason
    pub fn attempt(&mut self) -> Attempt<'_> {
        let (number, first) = next_attempt(self.attempts);
        self.attempts = counter_value(number);
        if first {
            tracing::info!(target: "cma::sandbox::reconciliation::telemetry",parent: None, "sandbox maintenance sweep started");
        }
        Attempt {
            sweep: self,
            started: Instant::now(),
            phase: Phase::Inventory,
            operation_started: None,
            samples: [Sample::default(); PHASE_COUNT],
            reason: "cancelled",
        }
    }
}

pub struct Attempt<'a> {
    sweep: &'a mut Telemetry,
    started: Instant,
    phase: Phase,
    operation_started: Option<Instant>,
    samples: [Sample; PHASE_COUNT],
    reason: &'static str,
}

impl Attempt<'_> {
    // formal: blocked — Tokio Instant sampling records the supplied telemetry phase | telemetry_reports_completed_phase_and_item_count
    pub fn start(&mut self, phase: Phase) {
        self.phase = phase;
        self.operation_started = Some(Instant::now());
    }

    // formal: blocked — Observe one pending operation and apply its verified phase and totals. | Tokio Instant and Duration | phase_slot selects the exact sample and recorded_sample derives the four new totals. | reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    pub fn record(&mut self, items: u64) {
        if let Some(started) = self.operation_started.take() {
            let sample = &mut self.samples[phase_slot(self.phase)];
            let (nanos, operations, phase_items, sweep_items) = recorded_sample(
                *sample,
                self.sweep.items,
                started.elapsed().as_nanos(),
                items,
            );
            duration_from_nanos(nanos, "overflow when adding durations");
            sample.nanos = nanos;
            sample.operations = counter_value(operations);
            sample.items = counter_value(phase_items);
            self.sweep.items = counter_value(sweep_items);
        }
    }

    // formal: no decision — Store the supplied fixed completion reason
    pub fn finish(&mut self, reason: &'static str) {
        self.reason = reason;
    }
}

// formal: core — Preserve rustc’s profile-dependent integer overflow effect for the proved count projection. | reconciliation_telemetry_rules::telemetry_counter
fn counter_value(total: u128) -> u64 {
    let (value, overflow) = telemetry_counter(total);
    // With overflow checks enabled, this traps exactly when the original addition would.
    let _ = u64::MAX + u64::from(overflow);
    value
}

// formal: blocked — Construct a Duration from the proved exact pair and preserve the original overflow failure. | std::time::Duration | duration_parts qualifies the range and supplies seconds and nanoseconds. | reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
fn duration_from_nanos(nanos: u128, overflow_message: &str) -> Duration {
    let (secs, subsec) = duration_parts(nanos).expect(overflow_message);
    Duration::new(secs, subsec)
}

impl Drop for Attempt<'_> {
    // formal: blocked — Dispatch the verified scope and phase reports, then the exact completion summary. | Tokio Instant, metrics and tracing | scope_sample, phase_at, phase_progress, attempt_items, telemetry_millis and sweep_completed govern the emitted data and gates. | reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    fn drop(&mut self) {
        // Also observe time spent in a cancelled/failed operation, without
        // claiming its uncertain effects as processed items.
        self.record(0);
        for (label, scope) in [("shard", Scope::Shard), ("global", Scope::Global)] {
            let sample = scope_sample(&self.samples, scope);
            let rows = counter_value(sample.items);
            let elapsed = duration_from_nanos(sample.nanos, "overflow in iter::sum over durations");
            if sample.observed {
                metrics::counter!("cma_reconciliation_sweeps_total", "scope" => label, "outcome" => self.reason).increment(1);
                metrics::counter!("cma_reconciliation_rows_total", "scope" => label)
                    .increment(rows);
                metrics::histogram!("cma_reconciliation_sweep_seconds", "scope" => label, "outcome" => self.reason).record(elapsed.as_secs_f64());
            }
        }
        for slot in 0..PHASE_COUNT {
            let phase = phase_at(slot).expect("each sample slot has a phase");
            let sample = self.samples[slot];
            if phase_progress(phase, sample.operations) {
                tracing::info!(target: "cma::sandbox::reconciliation::telemetry",parent: None,
                    phase = phase.name(), items_processed = sample.items,
                    operations = sample.operations, elapsed_ms = telemetry_millis(sample.nanos),
                    "sandbox maintenance phase progress"
                );
            }
        }
        tracing::info!(target: "cma::sandbox::reconciliation::telemetry",parent: None,
            phase = self.phase.name(), reason = self.reason,
            items_processed = counter_value(attempt_items(&self.samples)),
            elapsed_ms = telemetry_millis(self.started.elapsed().as_nanos()),
            sweep_elapsed_ms = telemetry_millis(self.sweep.started.elapsed().as_nanos()),
            attempt = self.sweep.attempts,
            "sandbox maintenance attempt completed"
        );
        if sweep_completed(self.reason) {
            tracing::info!(target: "cma::sandbox::reconciliation::telemetry",parent: None,
                elapsed_ms = telemetry_millis(self.sweep.started.elapsed().as_nanos()),
                attempts = self.sweep.attempts, items_processed = self.sweep.items,
                "sandbox maintenance sweep completed"
            );
        }
    }
}

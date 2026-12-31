//! Fixed categories only: never attach Sandbox IDs, errors or caller spans.
use std::time::Duration;
use tokio::time::Instant;

pub use crate::rules::Phase;

#[derive(Clone, Copy, Default)]
struct Sample {
    items: u64,
    elapsed: Duration,
    operations: u64,
}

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
    // formal: blocked — Tokio Instant, sample arrays and tracing first-attempt reporting | telemetry_reports_completed_phase_and_item_count
    pub fn attempt(&mut self) -> Attempt<'_> {
        self.attempts += 1;
        if self.attempts == 1 {
            tracing::info!(target: "cma::sandbox::reconciliation::telemetry",parent: None, "sandbox maintenance sweep started");
        }
        Attempt {
            sweep: self,
            started: Instant::now(),
            phase: Phase::Inventory,
            operation_started: None,
            samples: [Sample::default(); Phase::Complete as usize + 1],
            reason: "cancelled",
        }
    }
}

pub struct Attempt<'a> {
    sweep: &'a mut Telemetry,
    started: Instant,
    phase: Phase,
    operation_started: Option<Instant>,
    samples: [Sample; Phase::Complete as usize + 1],
    reason: &'static str,
}

impl Attempt<'_> {
    // formal: blocked — Tokio Instant sampling records the supplied telemetry phase | telemetry_reports_completed_phase_and_item_count
    pub fn start(&mut self, phase: Phase) {
        self.phase = phase;
        self.operation_started = Some(Instant::now());
    }

    // formal: blocked — Tokio Instant and Duration accumulation and telemetry counters | telemetry_reports_completed_phase_and_item_count
    pub fn record(&mut self, items: u64) {
        if let Some(started) = self.operation_started.take() {
            let sample = &mut self.samples[self.phase as usize];
            sample.elapsed += started.elapsed();
            sample.operations += 1;
            sample.items += items;
            self.sweep.items += items;
        }
    }

    // formal: no decision — Store the supplied fixed completion reason
    pub fn finish(&mut self, reason: &'static str) {
        self.reason = reason;
    }
}

impl Drop for Attempt<'_> {
    // formal: blocked — Tokio Instant, tracing and phase sample array aggregation | telemetry_reports_completed_phase_and_item_count
    fn drop(&mut self) {
        // Also observe time spent in a cancelled/failed operation, without
        // claiming its uncertain effects as processed items.
        self.record(0);
        for (scope, phases) in [
            ("shard", &[Phase::Authority, Phase::Candidates][..]),
            (
                "global",
                &[
                    Phase::OrphanInventory,
                    Phase::OrphanAuthority,
                    Phase::Runtimes,
                    Phase::HomeInventory,
                ][..],
            ),
        ] {
            let rows = phases
                .iter()
                .map(|phase| self.samples[*phase as usize].items)
                .sum::<u64>();
            let elapsed: Duration = phases
                .iter()
                .map(|phase| self.samples[*phase as usize].elapsed)
                .sum();
            if phases
                .iter()
                .any(|phase| self.samples[*phase as usize].operations > 0)
            {
                metrics::counter!("cma_reconciliation_sweeps_total", "scope" => scope, "outcome" => self.reason).increment(1);
                metrics::counter!("cma_reconciliation_rows_total", "scope" => scope)
                    .increment(rows);
                metrics::histogram!("cma_reconciliation_sweep_seconds", "scope" => scope, "outcome" => self.reason).record(elapsed.as_secs_f64());
            }
        }
        for phase in [
            Phase::Inventory,
            Phase::Authority,
            Phase::OrphanInventory,
            Phase::OrphanAuthority,
            Phase::Runtimes,
            Phase::HomeInventory,
            Phase::Policy,
            Phase::Candidates,
            Phase::Profiles,
            Phase::ManualUpdate,
            Phase::IdlePause,
        ] {
            let sample = self.samples[phase as usize];
            if sample.operations > 0 {
                tracing::info!(target: "cma::sandbox::reconciliation::telemetry",parent: None,
                    phase = phase.name(), items_processed = sample.items,
                    operations = sample.operations, elapsed_ms = sample.elapsed.as_millis() as u64,
                    "sandbox maintenance phase progress"
                );
            }
        }
        tracing::info!(target: "cma::sandbox::reconciliation::telemetry",parent: None,
            phase = self.phase.name(), reason = self.reason,
            items_processed = self.samples.iter().map(|sample| sample.items).sum::<u64>(),
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            sweep_elapsed_ms = self.sweep.started.elapsed().as_millis() as u64,
            attempt = self.sweep.attempts,
            "sandbox maintenance attempt completed"
        );
        if self.reason == "complete" {
            tracing::info!(target: "cma::sandbox::reconciliation::telemetry",parent: None,
                elapsed_ms = self.sweep.started.elapsed().as_millis() as u64,
                attempts = self.sweep.attempts, items_processed = self.sweep.items,
                "sandbox maintenance sweep completed"
            );
        }
    }
}

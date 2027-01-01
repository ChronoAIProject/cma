//! Complete-scan accounting on the shared periodic read-telemetry path.
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::{future::Future, time::Instant};

use super::scan::CompleteScan;
use crate::agent_log_segments::capture_legacy::LegacyScan;
use futures_util::future::BoxFuture;

#[doc(hidden)]
pub mod caller;
pub mod cooperative_budget;
pub mod execution_sections;
#[doc(hidden)]
pub mod rules;
pub use caller::ScanCaller;
use caller::CALLERS;
use cooperative_budget::{CooperativeBudget, Policy};
use execution_sections::{Clock, MonotonicClock, SectionStats};
use rules::{counted_micros, due_report, outcome_label, saturated_total, OutcomeLabel};

#[derive(Default)]
struct Totals {
    scans: AtomicU64,
    documents: AtomicU64,
    bytes: AtomicU64,
    duration_us: AtomicU64,
    changed: AtomicBool,
}
/// The totals of every caller. The process that owns the scans keeps and reports them.
pub struct Counters {
    totals: [[Totals; 2]; CALLERS.len()],
    ended: fn(SectionStats, u64),
}
impl Default for Counters {
    // formal: no decision — Start every counter at zero and observe no single scan.
    fn default() -> Self {
        Self::observed_by(|_, _| {})
    }
}
/// One complete validation attempt. No atomics or log events per document;
/// Drop retains consumed work and elapsed wall time on failure/cancellation.
pub struct Scan<C: Clock = MonotonicClock> {
    counters: Arc<Counters>,
    caller: ScanCaller,
    started: Instant,
    documents: u64,
    bytes: u64,
    success: bool,
    execution: CooperativeBudget<C>,
}
impl Scan {
    // formal: no decision — Start one scan on the given counters without pauses.
    pub fn new(counters: Arc<Counters>, caller: ScanCaller) -> Self {
        Self::from_parts(counters, caller, Policy::default(), MonotonicClock)
    }
}
impl<C: Clock> Scan<C> {
    // formal: no decision — Start with no work and no success.
    pub fn from_parts(
        counters: Arc<Counters>,
        caller: ScanCaller,
        policy: Policy,
        clock: C,
    ) -> Self {
        Self {
            counters,
            caller,
            started: Instant::now(),
            documents: 0,
            bytes: 0,
            success: false,
            execution: CooperativeBudget::new(policy, clock),
        }
    }
    // formal: no decision — Forward the read to the cooperative budget.
    pub fn observe<'a, F>(
        &'a mut self,
        future: F,
        record_poll: bool,
    ) -> impl Future<Output = F::Output> + Send + 'a
    where
        F: Future + Send + 'a,
    {
        self.execution.observe(future, record_poll)
    }
    // formal: core — Forward the checkpoint to the cooperative budget. | agent_log_storage::scan_telemetry::rules::checkpoint_step
    pub async fn checkpoint(&mut self) {
        self.execution.checkpoint().await;
    }
    // formal: no decision — Count one row and its encoded size.
    pub fn document(&mut self, encoded_bytes: usize) {
        self.documents = self.documents.saturating_add(1);
        self.bytes = self.bytes.saturating_add(encoded_bytes as u64);
    }
    // formal: no decision — Record that the scan reached its end.
    pub fn complete(&mut self) {
        self.success = true;
    }
    // formal: core — Name the outcome of this scan. | Rust | Only a completed scan is a success. | agent_log_storage::scan_telemetry::rules::outcome_label
    fn outcome(&self) -> OutcomeLabel {
        outcome_label(self.success)
    }
}
impl<C: Clock> Drop for Scan<C> {
    // formal: blocked — Record the work of this scan once, also after a failure or a cancellation. | metrics facade and tracing | No choice here. Decided by agent_log_storage::scan_telemetry::rules::outcome_label, agent_log_storage::scan_telemetry::rules::counted_micros and agent_log_storage::scan_telemetry::rules::saturated_total. | agent_log_scan_telemetry::an_ended_scan_is_counted_once_under_its_outcome
    fn drop(&mut self) {
        let (execution, yields) = self.execution.finish();
        (self.counters.ended)(execution, yields);
        let outcome = self.outcome();
        metrics::histogram!("cma_agent_log_scan_longest_section_seconds", "caller" => self.caller.name())
            .record(execution.longest_section.as_secs_f64());
        metrics::histogram!("cma_agent_log_scan_driver_poll_seconds", "caller" => self.caller.name())
            .record(execution.longest_poll.as_secs_f64());
        metrics::counter!("cma_agent_log_scan_yields_total", "caller" => self.caller.name())
            .increment(yields);
        tracing::debug!(target: "cma::store::agent_log_telemetry", parent: None, caller = self.caller.name(), documents = self.documents, bytes = self.bytes,
            outcome = outcome.name, sections = execution.sections, cooperative_yields = yields,
            longest_section_seconds = execution.longest_section.as_secs_f64(),
            longest_driver_poll_seconds = execution.longest_poll.as_secs_f64(),
            "Agent log scan execution sections");
        let totals = &self.counters.totals[self.caller.index()][outcome.index];
        add(&totals.scans, 1);
        add(&totals.documents, self.documents);
        add(&totals.bytes, self.bytes);
        add(
            &totals.duration_us,
            counted_micros(self.started.elapsed().as_micros()),
        );
        totals.changed.store(true, Ordering::Release);
    }
}
// formal: core — Add to a running total. | Rust atomics | A total stops at its largest value and zero changes nothing. | agent_log_storage::scan_telemetry::rules::saturated_total
fn add(counter: &AtomicU64, delta: u64) {
    if delta != 0 {
        let mut stored = counter.load(Ordering::Relaxed);
        loop {
            let total = saturated_total(stored, delta);
            let written =
                counter.compare_exchange_weak(stored, total, Ordering::Relaxed, Ordering::Relaxed);
            let Err(current) = written else {
                break;
            };
            stored = current;
        }
    }
}
impl Counters {
    // formal: no decision — Start at zero and pass the time of every ended scan on.
    pub fn observed_by(ended: fn(SectionStats, u64)) -> Self {
        Self {
            totals: std::array::from_fn(|_| std::array::from_fn(|_| Totals::default())),
            ended,
        }
    }
    /// Report every counter that changed since the last report.
    // formal: core — Report the counters with a new scan. | metrics and tracing | Keep the four names and the closed labels. | agent_log_storage::scan_telemetry::rules::due_report
    pub fn emit(&self) {
        for (classes, caller) in self.totals.iter().zip(CALLERS) {
            for (totals, success) in classes.iter().zip([false, true]) {
                let changed = totals.changed.swap(false, Ordering::Acquire);
                let Some(outcome) = due_report(changed, success) else {
                    continue;
                };
                let outcome = outcome.name;
                for (metric, counter) in [
                    ("cma_agent_log_scans_total", &totals.scans),
                    ("cma_agent_log_scan_documents_total", &totals.documents),
                    ("cma_agent_log_scan_bytes_total", &totals.bytes),
                    (
                        "cma_agent_log_scan_duration_microseconds_total",
                        &totals.duration_us,
                    ),
                ] {
                    metrics::counter!(metric, "caller" => caller.name(), "worker_step" => caller.worker_step(), "outcome" => outcome).absolute(counter.load(Ordering::Relaxed));
                    tracing::info!(target: "cma::store::agent_log_telemetry", parent: None, metric, caller = caller.name(),
                        worker_step = caller.worker_step(), outcome,
                        value = counter.load(Ordering::Relaxed), "complete Agent log scan counter");
                }
            }
        }
    }
    /// The scans, rows, bytes and microseconds of one caller and one outcome.
    // formal: core — Read the totals of one outcome. | Rust atomics | Use the place that the scan wrote. | agent_log_storage::scan_telemetry::rules::outcome_label
    pub fn snapshot(&self, caller: ScanCaller, success: bool) -> [u64; 4] {
        let totals = &self.totals[caller.index()][outcome_label(success).index];
        [
            &totals.scans,
            &totals.documents,
            &totals.bytes,
            &totals.duration_us,
        ]
        .map(|v| v.load(Ordering::Relaxed))
    }
}

impl<C: Clock> LegacyScan for Scan<C> {
    // formal: no decision — Forward the original timed cursor read to the budget.
    fn observe<'a, F>(&'a mut self, future: F, record_poll: bool) -> BoxFuture<'a, F::Output>
    where
        F: Future + Send + 'a,
    {
        Box::pin(Scan::observe(self, future, record_poll))
    }

    // formal: no decision — Forward the original encoded row size.
    fn document(&mut self, encoded_bytes: usize) {
        Scan::document(self, encoded_bytes);
    }

    // formal: no decision — Forward the completed scan observation.
    fn complete(&mut self) {
        Scan::complete(self);
    }
}

impl<C: Clock> CompleteScan for Scan<C> {
    // formal: core — Observe the existing cooperative checkpoint after each original row. | agent_log_storage::scan_telemetry::rules::checkpoint_step
    async fn checkpoint(&mut self) {
        Scan::checkpoint(self).await;
    }
}

#[cfg(test)]
#[path = "scan_telemetry/tests.rs"]
mod tests;

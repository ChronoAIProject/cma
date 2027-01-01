//! Content-free report generation diagnostics, including a stage cancelled by a deadline.
pub use crate::report_trace_rules::stages::Stage;
use crate::{
    report_trace_rules::{
        arithmetic::{elapsed_fields_for_log, recorded_micros, sample_total},
        stages::{initial_progress, observed_stage_label, Progress},
    },
    sandbox_metrics::Result,
};
use sha2::{Digest, Sha256};
use std::{future::Future, time::Instant};

const TARGET: &str = "cma::sandbox_metrics::report_trace";

// formal: no decision — Format the existing SHA-256 digest of the report ID's complete UTF-8 bytes as lowercase hexadecimal.
pub fn report_hash(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

// formal: core — Account for the exact sample and keep the compiler's original overflow behavior. | report_trace_rules::arithmetic::sample_total
fn add_sample(before: u64, increment: u64) -> u64 {
    match sample_total(before, increment) {
        Some(total) => total,
        // The legacy integer operation panics with overflow checks and wraps without them.
        None => before + increment,
    }
}

pub struct ReportTrace {
    hash: String,
    started: Instant,
    active: Option<(Stage, Instant)>,
    progress: Progress,
    elapsed_us: [u64; 6],
    calls: [u64; 6],
}

impl ReportTrace {
    // formal: core — Start the real clock with the proved untouched diagnostic state. | report_trace_rules::stages::initial_progress
    pub fn new(id: &str) -> Self {
        Self {
            hash: report_hash(id),
            started: Instant::now(),
            active: None,
            progress: initial_progress(),
            elapsed_us: [0; 6],
            calls: [0; 6],
        }
    }

    // formal: core — Apply the actual awaited stage result to its tracked diagnostic state. | report_trace_rules::stages::Progress::observe
    pub async fn stage<T>(
        &mut self,
        stage: Stage,
        future: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let started = Instant::now();
        self.active = Some((stage, started));
        let slot = stage.slot();
        self.calls[slot] = add_sample(self.calls[slot], 1);
        let result = future.await;
        self.elapsed_us[slot] = add_sample(
            self.elapsed_us[slot],
            recorded_micros(started.elapsed().as_micros()),
        );
        self.active = None;
        self.progress.observe(stage, result.is_ok());
        result
    }

    // formal: core — Forward the original completion result to the recorded diagnostic outcome. | report_trace_rules::stages::Progress::finish
    pub fn finish(&mut self, success: bool) {
        self.progress.finish(success);
    }
}

impl Drop for ReportTrace {
    // formal: core — Sample the cancelled stage using the live clock, then emit the traced timing and outcome at the detached tracing root. | report_trace_rules::arithmetic::elapsed_fields_for_log
    fn drop(&mut self) {
        if let Some((stage, started)) = self.active {
            let slot = stage.slot();
            self.elapsed_us[slot] = add_sample(
                self.elapsed_us[slot],
                recorded_micros(started.elapsed().as_micros()),
            );
        }
        let total_us = recorded_micros(self.started.elapsed().as_micros());
        // JSON formatters can attach a caller's current span to a parentless
        // event. An empty root keeps the caller's payload out of this event.
        let _root =
            tracing::info_span!(target: TARGET, parent: None, "usage_report_diagnostic").entered();
        tracing::info!(target: TARGET, parent:None,event="usage_report_generation_stages",report_hash=%self.hash,
            elapsed_ms=elapsed_fields_for_log(total_us, 0).0,
            other_us=elapsed_fields_for_log(total_us, self.elapsed_us.into_iter().fold(0, add_sample)).1,
            outcome=self.progress.outcome.label(),
            active_stage=observed_stage_label(self.active.map(|(stage, _)| stage)),
            failed_stage=observed_stage_label(self.progress.failed_stage),
            inventory_us=self.elapsed_us[0],allocation_us=self.elapsed_us[1],measured_us=self.elapsed_us[2],
            source_us=self.elapsed_us[3],write_us=self.elapsed_us[4],authority_us=self.elapsed_us[5],
            inventory_calls=self.calls[0],allocation_calls=self.calls[1],measured_calls=self.calls[2],
            source_calls=self.calls[3],write_calls=self.calls[4],authority_calls=self.calls[5],
            "Sandbox report generation stages");
    }
}

//! Content-free work observations. A staged write is never counted as a commit.
use std::time::Instant;

use super::TransactionLogError;
use layer2_core::sandbox::store::SandboxStoreError;

#[doc(hidden)]
pub mod rules;
use rules::{evidence_lag, phase_start, work_outcome, WorkResult};

pub struct Phase {
    started: Instant,
    phase: &'static str,
    rollover: bool,
    outcome: &'static str,
}

impl Phase {
    // formal: core — Start one work observation. | Metrics facade | Raise the gauge only for a reconciliation. | agent_log_segments::telemetry::rules::phase_start
    pub fn new(phase: &'static str, rollover: bool) -> Self {
        if phase_start(phase, rollover).in_flight {
            metrics::gauge!("cma_agent_log_segment_reconciliations_in_flight").increment(1);
        }
        Self {
            started: Instant::now(),
            phase,
            rollover,
            outcome: "cancelled",
        }
    }

    // formal: core — Name how the work ended. | Layer 2 and driver errors | Observe the result without its content. | agent_log_segments::telemetry::rules::work_outcome
    pub fn finish<T>(&mut self, result: &Result<T, TransactionLogError>) {
        self.outcome = work_outcome(match result {
            Ok(_) => WorkResult::Done,
            Err(TransactionLogError::Domain(error)) => domain_result(error),
            Err(TransactionLogError::Driver(_)) => WorkResult::Driver,
        });
    }

    // formal: core — Name what a reconciliation found. | Layer 2 errors | Observe the result without its content. | agent_log_segments::telemetry::rules::work_outcome
    pub fn reconciliation(
        &mut self,
        result: &Result<super::writer_reconcile::Outcome, SandboxStoreError>,
    ) {
        self.outcome = work_outcome(match result {
            Ok(super::writer_reconcile::Outcome::Recorded(_)) => WorkResult::Recorded,
            Ok(super::writer_reconcile::Outcome::Unknown) => WorkResult::Unknown,
            Err(error) => domain_result(error),
        });
    }
}

impl Drop for Phase {
    // formal: core — Report the work once and lower the gauge it raised. | Metrics facade and tracing | Ask the rule for the same phase as at the start. | agent_log_segments::telemetry::rules::phase_start
    fn drop(&mut self) {
        let start = phase_start(self.phase, self.rollover);
        if start.in_flight {
            metrics::gauge!("cma_agent_log_segment_reconciliations_in_flight").decrement(1);
        }
        let elapsed = self.started.elapsed().as_secs_f64();
        metrics::counter!("cma_agent_log_segment_work_total", "phase" => self.phase,
            "rollover" => start.rollover, "outcome" => self.outcome)
        .increment(1);
        metrics::histogram!("cma_agent_log_segment_work_seconds", "phase" => self.phase,
            "rollover" => start.rollover, "outcome" => self.outcome)
        .record(elapsed);
        tracing::debug!(
            target: "cma::store::agent_log_segments::telemetry",
            parent: None,
            phase = self.phase,
            rollover = start.rollover,
            outcome = self.outcome,
            elapsed_seconds = elapsed,
            "Agent log segment work finished"
        );
    }
}

#[doc(hidden)]
// formal: blocked — Name one domain error for the outcome rule. | Layer 2 store error | Decided by rules::work_outcome from this view. | agent_log_segment_schema::segment_work_sees_every_refusal_as_its_own_kind
pub fn domain_result(error: &SandboxStoreError) -> WorkResult {
    match error {
        SandboxStoreError::Conflict => WorkResult::Conflict,
        SandboxStoreError::SequenceConflict => WorkResult::SequenceConflict,
        SandboxStoreError::Corrupt(_) => WorkResult::Corrupt,
        SandboxStoreError::Unavailable(_) => WorkResult::Unavailable,
        _ => WorkResult::OtherRefusal,
    }
}

// formal: blocked — Sample the fixed sizes of one source. | metrics facade | No choice here. Every size is reported once. | agent_log_segment_schema::a_source_reports_each_of_its_sizes_once
pub fn source(head: &super::Head) {
    // Sampled distributions avoid IDs and never pretend to be fleet totals.
    for (quantity, value) in [
        ("active_bytes", head.active_bytes),
        ("active_entries", head.active_count),
        ("lifetime_bytes", head.lifetime_bytes),
        ("lifetime_entries", head.last_seq),
        ("closed_segments", head.active_ordinal),
    ] {
        metrics::histogram!("cma_agent_log_segment_source", "quantity" => quantity)
            .record(value as f64);
    }
}

// formal: core — Sample how far evidence is from its source. | Metrics facade | Report the distance beside its direction. | agent_log_segments::telemetry::rules::evidence_lag
pub fn lag(kind: &'static str, through: i64, expected: i64) {
    let (entries, direction) = evidence_lag(through, expected);
    metrics::histogram!("cma_agent_log_segment_evidence_lag_entries", "kind" => kind,
        "direction" => direction)
    .record(entries as f64);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_work_releases_in_flight_gauge_and_never_reports_a_commit() {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            let phase = Phase::new("reconcile", false);
            assert!(handle
                .render()
                .contains("cma_agent_log_segment_reconciliations_in_flight 1"));
            drop(phase);
            let mut phase = Phase::new("persist", true);
            phase.finish::<()>(&Err(SandboxStoreError::Conflict.into()));
            drop(phase);
            let mut phase = Phase::new("persist", false);
            phase.finish(&Ok(()));
            drop(phase);
            let mut phase = Phase::new("reconcile", false);
            phase.reconciliation(&Ok(super::super::writer_reconcile::Outcome::Unknown));
            drop(phase);
            lag("projection", 10, 12);
        });
        let text = handle.render();
        assert!(text.contains("cma_agent_log_segment_reconciliations_in_flight 0"));
        for outcome in ["cancelled", "conflict", "unknown", "ok"] {
            assert!(text.contains(&format!("outcome=\"{outcome}\"")));
        }
        assert!(text.contains("cma_agent_log_segment_evidence_lag_entries_sum{kind=\"projection\",direction=\"behind\"} 2"));
        assert!(!text.contains("committed"));
    }
}

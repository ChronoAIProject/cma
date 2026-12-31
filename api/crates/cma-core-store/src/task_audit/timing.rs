use super::{
    evidence_timing::EvidenceTiming,
    rules::{audit_sample_deadline, audit_sample_outcome, EvidenceRead},
    Result,
};
use crate::child_writer_claim_diagnostics::rules::claim_elapsed_millis;
use std::time::Duration;
use tokio::time::{timeout, Instant};

#[derive(Clone, Copy, Debug)]
pub enum Phase {
    IndexCheck,
    SnapshotSetup,
    AdmissionCount,
    AdmissionCursor,
    TerminalEvidence,
    ReportAssembly,
    IndexRecheck,
    TransactionAbort,
}

pub struct SampleTiming {
    started: Instant,
    phase_started: Instant,
    active: Phase,
    elapsed_ms: [Option<u64>; Phase::TransactionAbort as usize + 1],
}

impl SampleTiming {
    // formal: no decision — Start the sample and its first phase at one instant.
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            phase_started: now,
            active: Phase::IndexCheck,
            elapsed_ms: [None; Phase::TransactionAbort as usize + 1],
        }
    }

    // formal: core — Record the active phase in the existing unsigned milliseconds. | child_writer_claim_diagnostics::rules::claim_elapsed_millis
    fn record_elapsed(&mut self, now: Instant) {
        self.elapsed_ms[self.active as usize] =
            Some(claim_elapsed_millis((now - self.phase_started).as_millis()));
    }

    // formal: no decision — Record the phase that ends, then start the next at the same instant.
    pub fn enter(&mut self, phase: Phase) {
        let now = Instant::now();
        self.record_elapsed(now);
        self.active = phase;
        self.phase_started = now;
    }

    // formal: core — Report every recorded phase and evidence total in the existing unsigned milliseconds. | child_writer_claim_diagnostics::rules::claim_elapsed_millis
    fn log(mut self, outcome: &'static str) {
        let now = Instant::now();
        self.record_elapsed(now);
        let evidence = EvidenceTiming::take();
        let agent = evidence.total(EvidenceRead::Agent);
        let segmented = evidence.total(EvidenceRead::SegmentedPoint);
        let integrity = evidence.total(EvidenceRead::LegacyIntegrityPoint);
        let scan = evidence.total(EvidenceRead::LegacyScan);
        let (partial_kind, partial_ms) = evidence.partial(now);
        tracing::info!(
            target: "cma::store::task_audit::timing",
            parent: None,
            event = "task_audit_sample_timing",
            outcome,
            last_phase = ?self.active,
            elapsed_ms = claim_elapsed_millis((now - self.started).as_millis()),
            index_check_ms = self.elapsed_ms[Phase::IndexCheck as usize],
            snapshot_setup_ms = self.elapsed_ms[Phase::SnapshotSetup as usize],
            admission_count_ms = self.elapsed_ms[Phase::AdmissionCount as usize],
            admission_cursor_ms = self.elapsed_ms[Phase::AdmissionCursor as usize],
            terminal_evidence_ms = self.elapsed_ms[Phase::TerminalEvidence as usize],
            agent_lookup_ms = agent.elapsed_ms(),
            agent_lookups_completed = agent.completed,
            segmented_point_lookup_ms = segmented.elapsed_ms(),
            segmented_point_lookups_completed = segmented.completed,
            legacy_integrity_point_lookup_ms = integrity.elapsed_ms(),
            legacy_integrity_point_lookups_completed = integrity.completed,
            legacy_scan_ms = scan.elapsed_ms(),
            legacy_scans_completed = scan.completed,
            terminal_evidence_partial_kind = partial_kind,
            terminal_evidence_partial_ms = partial_ms,
            report_assembly_ms = self.elapsed_ms[Phase::ReportAssembly as usize],
            index_recheck_ms = self.elapsed_ms[Phase::IndexRecheck as usize],
            transaction_abort_ms = self.elapsed_ms[Phase::TransactionAbort as usize],
            "Task audit sample timing"
        );
    }
}

// formal: blocked — Execute the exact sample deadline and outcome. | Tokio timeout, the scoped evidence accumulator and tracing | Decided by task_audit::rules::audit_sample_deadline and task_audit::rules::audit_sample_outcome. | task_audit::a_sample_ends_at_its_exact_deadline
pub async fn sample<T>(run: impl AsyncFnOnce(&mut SampleTiming) -> Result<T>) -> Result<T> {
    // Keep the timing state outside the future the deadline cancels.
    EvidenceTiming::scope(async move {
        let mut timing = SampleTiming::new();
        let result = timeout(
            Duration::from_secs(audit_sample_deadline()),
            run(&mut timing),
        )
        .await;
        let completion = audit_sample_outcome(result.ok());
        timing.log(completion.outcome);
        completion.result
    })
    .await
}

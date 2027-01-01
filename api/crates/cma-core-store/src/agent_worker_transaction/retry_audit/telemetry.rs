//! Bounded retry-verification counters; no Agent identities or failure contents.
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::Document;

use crate::agent_log_storage::{parse_integrity, INTEGRITY_FIELD};

pub mod rules;
use rules::{
    close_labels, decision_label, fallback_reason, outcome_label, settlement_step, step_name,
    ProofPosition,
};
pub use rules::{ReadDecision, Verification, WorkerStep};

#[derive(Clone, Copy)]
pub struct CloseRetry {
    mode: &'static str,
    cohort: &'static str,
}

impl CloseRetry {
    // formal: core — Name the switch and the cohort of one close retry. | static text | Keep both fixed labels for its counters. | agent_worker_transaction::retry_audit::telemetry::rules::close_labels
    fn new(enabled: bool, selected: bool) -> Self {
        let (mode, cohort) = close_labels(enabled, selected);
        Self { mode, cohort }
    }

    // formal: blocked — Register the counter of eligible attempts. | metrics recorder | The recorder receives both fixed labels. | retry_audit_telemetry::close_retry_exports_empty_exposure_and_separate_verification_decisions
    fn eligible_counter(self) -> metrics::Counter {
        metrics::counter!("cma_agent_close_retry_eligible_attempts_total",
            "mode" => self.mode, "cohort" => self.cohort)
    }

    // formal: blocked — Export both cohorts at zero before the first attempt. | metrics recorder | The recorder receives zero for each cohort. | retry_audit_telemetry::close_retry_exports_empty_exposure_and_separate_verification_decisions
    pub fn initialize(enabled: bool) {
        for selected in [false, true] {
            Self::new(enabled, selected).eligible_counter().absolute(0);
        }
    }

    /// An eligible proposal can still fail snapshot verification or publication.
    // formal: blocked — Count one eligible attempt. | metrics recorder | The recorder adds one under both fixed labels. | retry_audit_telemetry::close_retry_exports_empty_exposure_and_separate_verification_decisions
    pub fn observe(enabled: bool, selected: bool) -> Self {
        let retry = Self::new(enabled, selected);
        retry.eligible_counter().increment(1);
        retry
    }

    // formal: core — Count one decision under its fixed label. | metrics recorder | Add one under the labels of this retry. | agent_worker_transaction::retry_audit::telemetry::rules::decision_label
    pub fn verification(self, decision: ReadDecision) {
        metrics::counter!("cma_agent_close_retry_verification_total",
            "mode" => self.mode, "cohort" => self.cohort, "decision" => decision_label(decision))
        .increment(1);
    }
}

/// Counts verification decisions per transaction attempt, independently of commit.
// formal: core — Count the reads of a capacity settlement under its own step. | metrics recorder | Count the decision of a close retry first, then the settlement read. | agent_worker_transaction::retry_audit::telemetry::rules::settlement_step
pub fn read(step: WorkerStep<'static>, close_retry: Option<CloseRetry>, decision: ReadDecision) {
    if let Some(retry) = close_retry {
        retry.verification(decision);
    }
    if let Some(step) = settlement_step(step) {
        metrics::counter!("cma_agent_capacity_settlement_reads_total",
            "worker_step" => step, "decision" => decision_label(decision))
        .increment(1);
    }
}

// formal: core — Count one audit outcome under its fixed label. | metrics recorder | Add one under the step of the reader. | agent_worker_transaction::retry_audit::telemetry::rules::outcome_label
pub fn record(step: WorkerStep<'static>, verification: Verification) {
    metrics::counter!("cma_agent_retry_audits_total",
        "worker_step" => step_name(step), "outcome" => outcome_label(verification))
    .increment(1);
}

/// Called only after the authoritative trusted-summary check chose a fallback.
/// Reuse its parser for classification; telemetry never grants bounded access.
// formal: core — Name why the stored proof was refused. | BSON decoder and metrics recorder | Read the stored proof again and compare its position with the current Agent. | agent_worker_transaction::retry_audit::telemetry::rules::fallback_reason
pub fn fallback(
    step: WorkerStep<'static>,
    agent: &Agent,
    row: &Document,
) -> Result<(), SandboxStoreError> {
    let proof = parse_integrity(row)?.map(|proof| ProofPosition {
        head_seq: proof.head_seq,
        revision: proof.bound_agent_revision,
    });
    let current = ProofPosition {
        head_seq: agent.conversation.last_seq,
        revision: agent.revision,
    };
    metrics::counter!("cma_agent_retry_audit_fallbacks_total",
        "worker_step" => step_name(step),
        "reason" => fallback_reason(row.get(INTEGRITY_FIELD), proof, current))
    .increment(1);
    Ok(())
}

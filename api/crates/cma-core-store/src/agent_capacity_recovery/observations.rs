//! Bounded discovery metrics independent of caller span formatting.
use std::time::Instant;

use layer2_core::sandbox::agent_capacity_recovery::{
    ports::{CommitOutcome, RecoveryError},
    CapacityRecoveryDisposition,
};
use mongodb::error::{Error, ErrorKind};

pub mod rules;
use rules::{
    commit_cohort, driver_failure, outcome_label, phase_label, preflight_cohort, stage_label,
    DriverFailure, ReportedCommit, ReportedDisposition,
};
pub use rules::{Outcome, Phase, Stage};

pub struct Observation {
    phase: Phase,
    outcome: &'static str,
    started: Instant,
}

impl Observation {
    // formal: blocked — Start the timer and report cancellation until a result is set. | Rust monotonic clock | The clock supplies the start time. | recovery_observations::labels_follow_the_reported_result
    pub fn new(phase: Phase) -> Self {
        Self {
            phase,
            // A polled operation dropped before a result must remain visible.
            outcome: "cancelled",
            started: Instant::now(),
        }
    }

    // formal: no decision — Replace the reported phase.
    pub fn phase(&mut self, phase: Phase) {
        self.phase = phase;
    }

    // formal: no decision — Set the success label.
    pub fn complete(&mut self) {
        self.outcome = "success";
    }

    // formal: no decision — Set the absent label.
    pub fn absent(&mut self) {
        self.outcome = "absent";
    }

    // formal: no decision — Set the deadline label and return the unavailable error.
    pub fn deadline(&mut self) -> RecoveryError {
        self.outcome = "deadline";
        RecoveryError::Unavailable
    }

    // formal: no decision — Set the invalid evidence label of the candidate check.
    pub fn invalid(&mut self) {
        self.phase = Phase::CandidateValidation;
        self.outcome = "invalid_evidence";
    }

    // formal: core — Label an expired server time limit as a deadline and every other failure as a driver failure. | library type | Copy the optional command code from the driver error. | agent_capacity_recovery::observations::rules::driver_failure
    pub fn driver(&mut self, error: &Error) -> RecoveryError {
        let command = match error.kind.as_ref() {
            ErrorKind::Command(error) => Some(error.code),
            _ => None,
        };
        self.outcome = match driver_failure(command) {
            DriverFailure::Deadline => "deadline",
            DriverFailure::Driver => "driver",
        };
        RecoveryError::Unavailable
    }
}

impl Drop for Observation {
    // formal: blocked — Emit the counter and duration with the current labels. | metrics recorder and Rust monotonic clock | The recorder receives the two current labels and the elapsed seconds once. | recovery_observations::labels_follow_the_reported_result
    fn drop(&mut self) {
        let phase = phase_label(self.phase);
        let outcome = self.outcome;
        let elapsed = self.started.elapsed();
        metrics::counter!("cma_capacity_recovery_discovery_total", "phase" => phase,
            "outcome" => outcome)
        .increment(1);
        metrics::histogram!("cma_capacity_recovery_discovery_seconds", "phase" => phase)
            .record(elapsed.as_secs_f64());
    }
}

// formal: blocked — Emit one counter with the fixed labels of the supplied stage and outcome. | metrics recorder | The recorder receives both labels once. | recovery_observations::labels_follow_the_reported_result
pub fn cohort(stage: Stage, outcome: Outcome) {
    metrics::counter!("cma_capacity_recovery_cohort_total", "stage" => stage_label(stage),
        "outcome" => outcome_label(outcome))
    .increment(1);
}

// The verifier does not see the disposition or the commit result. Each function below renames their
// values one by one and decides nothing else.
impl From<CapacityRecoveryDisposition> for ReportedDisposition {
    // formal: blocked — Give each recovery disposition its reported value. | Sandbox Domain recovery disposition | The verifier does not see the value; the test names every one. | recovery_observations::every_result_is_reported_as_itself
    fn from(disposition: CapacityRecoveryDisposition) -> Self {
        use CapacityRecoveryDisposition as D;
        match disposition {
            D::EvidenceRequired => Self::EvidenceRequired,
            D::ContinueOriginalWork => Self::ContinueOriginalWork,
            D::ParentRecoveryRequired => Self::ParentRecoveryRequired,
            D::ParentNotReady => Self::ParentNotReady,
            D::CleanupOnly => Self::CleanupOnly,
            D::TerminalPreserved => Self::TerminalPreserved,
            D::LeaseActive => Self::LeaseActive,
            D::NotCapacityFailure => Self::NotCapacityFailure,
            D::LineageMismatch => Self::LineageMismatch,
            D::InvalidState => Self::InvalidState,
            D::NativeIdentityRequired => Self::NativeIdentityRequired,
            D::HomeIdentityRequired => Self::HomeIdentityRequired,
            D::OpenReceiptRequired => Self::OpenReceiptRequired,
            D::EffectReconciliationRequired => Self::EffectReconciliationRequired,
            D::FailureEvidenceMismatch => Self::FailureEvidenceMismatch,
            D::SourceChanged => Self::SourceChanged,
        }
    }
}

impl<T> From<&Result<CommitOutcome<T>, RecoveryError>> for ReportedCommit {
    // formal: blocked — Give each commit result its reported value; every error but a refused authority is a failure. | Layer 2 commit outcome and recovery error | The verifier does not see the result; the test names every one. | recovery_observations::every_result_is_reported_as_itself
    fn from(result: &Result<CommitOutcome<T>, RecoveryError>) -> Self {
        match result {
            Ok(CommitOutcome::Recorded(_)) => Self::Recorded,
            Ok(CommitOutcome::KnownAbort) => Self::KnownAbort,
            Ok(CommitOutcome::Unknown) => Self::Unknown,
            Err(RecoveryError::Unauthorized) => Self::Unauthorized,
            Err(_) => Self::Failed,
        }
    }
}

// formal: core — Count one scanned preflight and its selected cohort. | library type | Pass the reported disposition and emit the selected labels. | agent_capacity_recovery::observations::rules::preflight_cohort
pub fn preflight(disposition: CapacityRecoveryDisposition) {
    cohort(Stage::Scanned, Outcome::Observed);
    let (stage, outcome) = preflight_cohort(disposition.into());
    cohort(stage, outcome);
}

// formal: core — Count one commit under its selected cohort. | library type | Pass the reported result and emit the selected labels. | agent_capacity_recovery::observations::rules::commit_cohort
pub fn commit<T>(stage: Stage, result: &Result<CommitOutcome<T>, RecoveryError>) {
    if let Some((stage, outcome)) = commit_cohort(stage, result.into()) {
        cohort(stage, outcome);
    }
}

#[cfg(test)]
mod tests;

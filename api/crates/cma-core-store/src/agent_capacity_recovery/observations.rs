//! Bounded discovery metrics independent of caller span formatting.
use std::time::Instant;

use layer2_core::sandbox::agent_capacity_recovery::{
    ports::{CommitOutcome, RecoveryError},
    CapacityRecoveryDisposition,
};
use mongodb::error::{Error, ErrorKind};

pub mod rules;
use rules::{
    commit_cohort, driver_failure, preflight_cohort, DriverFailure, ReportedCommit,
    ReportedDisposition,
};
pub use rules::{Outcome, Stage};

#[derive(Clone, Copy)]
pub enum Phase {
    Presence,
    AdmittedQuery,
    ExpiredQuery,
    CandidateValidation,
}

impl Phase {
    // formal: no decision — Return the fixed metric label of this phase.
    fn label(&self) -> &'static str {
        match self {
            Self::Presence => "presence",
            Self::AdmittedQuery => "admitted_query",
            Self::ExpiredQuery => "expired_query",
            Self::CandidateValidation => "candidate_validation",
        }
    }
}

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
        let phase = self.phase.label();
        let outcome = self.outcome;
        let elapsed = self.started.elapsed();
        metrics::counter!("cma_capacity_recovery_discovery_total", "phase" => phase,
            "outcome" => outcome)
        .increment(1);
        metrics::histogram!("cma_capacity_recovery_discovery_seconds", "phase" => phase)
            .record(elapsed.as_secs_f64());
    }
}

// formal: no decision — Return the fixed metric label of this stage.
fn stage_label(stage: &Stage) -> &'static str {
    match stage {
        Stage::Scanned => "scanned",
        Stage::Eligible => "eligible",
        Stage::Admitted => "admitted",
        Stage::Completed => "completed",
        Stage::Skipped => "skipped",
        Stage::Blocked => "blocked",
    }
}

// formal: no decision — Return the fixed metric label of this outcome.
fn outcome_label(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Observed => "observed",
        Outcome::Committed => "committed",
        Outcome::Replay => "replay",
        Outcome::Refused => "refused",
        Outcome::KnownAbort => "known_abort",
        Outcome::Unknown => "unknown",
    }
}

// formal: blocked — Emit one counter with the fixed labels of the supplied stage and outcome. | metrics recorder | The recorder receives both labels once. | recovery_observations::labels_follow_the_reported_result
pub fn cohort(stage: Stage, outcome: Outcome) {
    metrics::counter!("cma_capacity_recovery_cohort_total", "stage" => stage_label(&stage),
        "outcome" => outcome_label(&outcome))
    .increment(1);
}

// formal: core — Count one scanned preflight and its selected cohort. | library type | Rename the disposition and emit the selected labels. | agent_capacity_recovery::observations::rules::preflight_cohort
pub fn preflight(disposition: CapacityRecoveryDisposition) {
    cohort(Stage::Scanned, Outcome::Observed);
    use CapacityRecoveryDisposition as D;
    use ReportedDisposition as R;
    let reported = match disposition {
        D::EvidenceRequired => R::EvidenceRequired,
        D::ContinueOriginalWork => R::ContinueOriginalWork,
        D::ParentRecoveryRequired => R::ParentRecoveryRequired,
        D::ParentNotReady => R::ParentNotReady,
        D::CleanupOnly => R::CleanupOnly,
        D::TerminalPreserved => R::TerminalPreserved,
        D::LeaseActive => R::LeaseActive,
        D::NotCapacityFailure => R::NotCapacityFailure,
        D::LineageMismatch => R::LineageMismatch,
        D::InvalidState => R::InvalidState,
        D::NativeIdentityRequired => R::NativeIdentityRequired,
        D::HomeIdentityRequired => R::HomeIdentityRequired,
        D::OpenReceiptRequired => R::OpenReceiptRequired,
        D::EffectReconciliationRequired => R::EffectReconciliationRequired,
        D::FailureEvidenceMismatch => R::FailureEvidenceMismatch,
        D::SourceChanged => R::SourceChanged,
    };
    let (stage, outcome) = preflight_cohort(reported);
    cohort(stage, outcome);
}

// formal: core — Count one commit under its selected cohort. | library type | Rename the commit result and emit the selected labels. | agent_capacity_recovery::observations::rules::commit_cohort
pub fn commit<T>(stage: Stage, result: &Result<CommitOutcome<T>, RecoveryError>) {
    let commit = match result {
        Ok(CommitOutcome::Recorded(_)) => ReportedCommit::Recorded,
        Ok(CommitOutcome::KnownAbort) => ReportedCommit::KnownAbort,
        Ok(CommitOutcome::Unknown) => ReportedCommit::Unknown,
        Err(RecoveryError::Unauthorized) => ReportedCommit::Unauthorized,
        Err(_) => ReportedCommit::Failed,
    };
    if let Some((stage, outcome)) = commit_cohort(stage, commit) {
        cohort(stage, outcome);
    }
}

#[cfg(test)]
mod tests;

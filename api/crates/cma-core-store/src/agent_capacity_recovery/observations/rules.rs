//! Select the metric labels of one capacity recovery observation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverFailure {
    Deadline,
    Driver,
}

/// The step of one discovery that a metric names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Presence,
    AdmittedQuery,
    ExpiredQuery,
    CandidateValidation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Scanned,
    Eligible,
    Admitted,
    Completed,
    Skipped,
    Blocked,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Observed,
    Committed,
    Replay,
    Refused,
    KnownAbort,
    Unknown,
}

/// The reported recovery disposition, one name per stored variant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ReportedDisposition {
    EvidenceRequired,
    ContinueOriginalWork,
    ParentRecoveryRequired,
    ParentNotReady,
    CleanupOnly,
    TerminalPreserved,
    LeaseActive,
    NotCapacityFailure,
    LineageMismatch,
    InvalidState,
    NativeIdentityRequired,
    HomeIdentityRequired,
    OpenReceiptRequired,
    EffectReconciliationRequired,
    FailureEvidenceMismatch,
    SourceChanged,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ReportedCommit {
    Recorded,
    KnownAbort,
    Unknown,
    Unauthorized,
    Failed,
}

// Rule — Only the server's expired time limit, code 50, counts as a deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_driver_failure_rule(command, result)))]
pub fn driver_failure(command: Option<i32>) -> DriverFailure {
    match command {
        Some(50) => DriverFailure::Deadline,
        _ => DriverFailure::Driver,
    }
}

// Rule — A preflight counts work that can continue as eligible, finished work as skipped and all other work as refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_preflight_cohort_rule(disposition, result)))]
pub fn preflight_cohort(disposition: ReportedDisposition) -> (Stage, Outcome) {
    use ReportedDisposition as D;
    match disposition {
        D::EvidenceRequired | D::ContinueOriginalWork => (Stage::Eligible, Outcome::Observed),
        D::CleanupOnly | D::TerminalPreserved | D::NotCapacityFailure => {
            (Stage::Skipped, Outcome::Observed)
        }
        _ => (Stage::Blocked, Outcome::Refused),
    }
}

// Rule — Count a commit only when recorded, keep an uncertain commit apart, and omit an unauthorized caller.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_commit_cohort_rule(stage, commit, result)))]
pub fn commit_cohort(stage: Stage, commit: ReportedCommit) -> Option<(Stage, Outcome)> {
    match commit {
        ReportedCommit::Recorded => Some((stage, Outcome::Committed)),
        ReportedCommit::KnownAbort => Some((Stage::Blocked, Outcome::KnownAbort)),
        ReportedCommit::Unknown => Some((Stage::Blocked, Outcome::Unknown)),
        ReportedCommit::Unauthorized => None,
        ReportedCommit::Failed => Some((Stage::Blocked, Outcome::Refused)),
    }
}

// Rule — Every phase has its own fixed metric label.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures recovery_phase_label_rule(phase, name)))]
pub fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Presence => "presence",
        Phase::AdmittedQuery => "admitted_query",
        Phase::ExpiredQuery => "expired_query",
        Phase::CandidateValidation => "candidate_validation",
    }
}

// Rule — Every stage has its own fixed metric label.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures recovery_stage_label_rule(stage, name)))]
pub fn stage_label(stage: Stage) -> &'static str {
    match stage {
        Stage::Scanned => "scanned",
        Stage::Eligible => "eligible",
        Stage::Admitted => "admitted",
        Stage::Completed => "completed",
        Stage::Skipped => "skipped",
        Stage::Blocked => "blocked",
    }
}

// Rule — Every outcome has its own fixed metric label.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures recovery_outcome_label_rule(outcome, name)))]
pub fn outcome_label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Observed => "observed",
        Outcome::Committed => "committed",
        Outcome::Replay => "replay",
        Outcome::Refused => "refused",
        Outcome::KnownAbort => "known_abort",
        Outcome::Unknown => "unknown",
    }
}

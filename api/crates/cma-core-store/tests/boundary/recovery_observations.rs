use cma_core_store::agent_capacity_recovery::observations::rules::{
    commit_cohort, driver_failure, preflight_cohort, DriverFailure, Outcome, ReportedCommit,
    ReportedDisposition as D, Stage,
};

#[test]
fn labels_follow_the_reported_result() {
    assert_eq!(driver_failure(Some(50)), DriverFailure::Deadline);
    for command in [None, Some(0), Some(2), Some(-50)] {
        assert_eq!(driver_failure(command), DriverFailure::Driver);
    }
    for (group, expected) in [
        (
            &[D::EvidenceRequired, D::ContinueOriginalWork][..],
            (Stage::Eligible, Outcome::Observed),
        ),
        (
            &[D::CleanupOnly, D::TerminalPreserved, D::NotCapacityFailure],
            (Stage::Skipped, Outcome::Observed),
        ),
        (
            &[
                D::ParentRecoveryRequired,
                D::ParentNotReady,
                D::LeaseActive,
                D::LineageMismatch,
                D::InvalidState,
                D::NativeIdentityRequired,
                D::HomeIdentityRequired,
                D::OpenReceiptRequired,
                D::EffectReconciliationRequired,
                D::FailureEvidenceMismatch,
                D::SourceChanged,
            ],
            (Stage::Blocked, Outcome::Refused),
        ),
    ] {
        for disposition in group {
            assert_eq!(preflight_cohort(*disposition), expected, "{disposition:?}");
        }
    }
    for (commit, expected) in [
        (
            ReportedCommit::Recorded,
            Some((Stage::Admitted, Outcome::Committed)),
        ),
        (
            ReportedCommit::KnownAbort,
            Some((Stage::Blocked, Outcome::KnownAbort)),
        ),
        (
            ReportedCommit::Unknown,
            Some((Stage::Blocked, Outcome::Unknown)),
        ),
        (
            ReportedCommit::Failed,
            Some((Stage::Blocked, Outcome::Refused)),
        ),
        (ReportedCommit::Unauthorized, None),
    ] {
        assert_eq!(commit_cohort(Stage::Admitted, commit), expected);
    }
}

#[test]
fn metric_labels_keep_their_names() {
    use cma_core_store::agent_capacity_recovery::observations::rules::{
        outcome_label, phase_label, stage_label, Phase,
    };

    for (value, name) in [
        (Phase::Presence, "presence"),
        (Phase::AdmittedQuery, "admitted_query"),
        (Phase::ExpiredQuery, "expired_query"),
        (Phase::CandidateValidation, "candidate_validation"),
    ] {
        assert_eq!(phase_label(value), name);
    }
    for (value, name) in [
        (Stage::Scanned, "scanned"),
        (Stage::Eligible, "eligible"),
        (Stage::Admitted, "admitted"),
        (Stage::Completed, "completed"),
        (Stage::Skipped, "skipped"),
        (Stage::Blocked, "blocked"),
    ] {
        assert_eq!(stage_label(value), name);
    }
    for (value, name) in [
        (Outcome::Observed, "observed"),
        (Outcome::Committed, "committed"),
        (Outcome::Replay, "replay"),
        (Outcome::Refused, "refused"),
        (Outcome::KnownAbort, "known_abort"),
        (Outcome::Unknown, "unknown"),
    ] {
        assert_eq!(outcome_label(value), name);
    }
}

#[test]
fn every_result_is_reported_as_itself() {
    use layer2_core::sandbox::agent_capacity_recovery::{
        ports::{CommitOutcome, RecoveryError},
        CapacityRecoveryDisposition as Stored,
    };

    for (stored, reported) in [
        (Stored::EvidenceRequired, D::EvidenceRequired),
        (Stored::ContinueOriginalWork, D::ContinueOriginalWork),
        (Stored::ParentRecoveryRequired, D::ParentRecoveryRequired),
        (Stored::ParentNotReady, D::ParentNotReady),
        (Stored::CleanupOnly, D::CleanupOnly),
        (Stored::TerminalPreserved, D::TerminalPreserved),
        (Stored::LeaseActive, D::LeaseActive),
        (Stored::NotCapacityFailure, D::NotCapacityFailure),
        (Stored::LineageMismatch, D::LineageMismatch),
        (Stored::InvalidState, D::InvalidState),
        (Stored::NativeIdentityRequired, D::NativeIdentityRequired),
        (Stored::HomeIdentityRequired, D::HomeIdentityRequired),
        (Stored::OpenReceiptRequired, D::OpenReceiptRequired),
        (
            Stored::EffectReconciliationRequired,
            D::EffectReconciliationRequired,
        ),
        (Stored::FailureEvidenceMismatch, D::FailureEvidenceMismatch),
        (Stored::SourceChanged, D::SourceChanged),
    ] {
        assert_eq!(format!("{:?}", D::from(stored)), format!("{reported:?}"));
    }
    for (result, reported) in [
        (Ok(CommitOutcome::Recorded(7)), ReportedCommit::Recorded),
        (Ok(CommitOutcome::KnownAbort), ReportedCommit::KnownAbort),
        (Ok(CommitOutcome::Unknown), ReportedCommit::Unknown),
        (
            Err(RecoveryError::Unauthorized),
            ReportedCommit::Unauthorized,
        ),
        (Err(RecoveryError::Disabled), ReportedCommit::Failed),
        (Err(RecoveryError::Unavailable), ReportedCommit::Failed),
        (Err(RecoveryError::Conflict), ReportedCommit::Failed),
        (
            Err(RecoveryError::WorkspaceCapacityFull { limit: 1, live: 1 }),
            ReportedCommit::Failed,
        ),
        (Err(RecoveryError::InvalidEvidence), ReportedCommit::Failed),
        (
            Err(RecoveryError::Disposition(Stored::LeaseActive)),
            ReportedCommit::Failed,
        ),
    ] {
        assert_eq!(
            format!("{:?}", ReportedCommit::from(&result)),
            format!("{reported:?}")
        );
    }
}

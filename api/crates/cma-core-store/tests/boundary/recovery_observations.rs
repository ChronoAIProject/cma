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

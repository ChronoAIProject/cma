use cma_core_store::home_backups::store_rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::home_backup::{HomeBackupError, HomeBackupScheduleState};

#[test]
fn only_a_schedule_at_its_start_is_stored() {
    use HomeBackupScheduleState::{Active, Erasing, Retiring};
    assert!(home_backup_schedule_starts(Active, 1, 1, false, false));
    for (state, revision, next_fence, leased, capturing) in [
        (Retiring, 1, 1, false, false),
        (Erasing, 1, 1, false, false),
        (Active, 0, 1, false, false),
        (Active, 2, 1, false, false),
        (Active, 1, 0, false, false),
        (Active, 1, 2, false, false),
        (Active, 1, 1, true, false),
        (Active, 1, 1, false, true),
    ] {
        assert!(!home_backup_schedule_starts(
            state, revision, next_fence, leased, capturing
        ));
    }
}

#[test]
fn an_unknown_commit_is_not_a_conflict() {
    for (outcome, error) in [
        (CommitResolution::Committed, None),
        (
            CommitResolution::Retry("aborted"),
            Some(HomeBackupError::Conflict),
        ),
        (
            CommitResolution::Unknown("no answer"),
            Some(HomeBackupError::CommitUnknown),
        ),
        (
            CommitResolution::Failed("refused"),
            Some(HomeBackupError::Unavailable),
        ),
    ] {
        assert_eq!(home_backup_commit_error(&outcome), error);
    }
}

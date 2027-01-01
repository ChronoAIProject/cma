use cma_core_store::home_backups::store_rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::home_backup::{HomeBackupError, HomeBackupScheduleState};
use vstd::prelude::*;

verus! {

fn check_schedule_start() {
    let new = home_backup_schedule_starts(HomeBackupScheduleState::Active, 1, 1, false, false);
    let retiring = home_backup_schedule_starts(HomeBackupScheduleState::Retiring, 1, 1, false, false);
    let changed = home_backup_schedule_starts(HomeBackupScheduleState::Active, 2, 1, false, false);
    let claimed = home_backup_schedule_starts(HomeBackupScheduleState::Active, 1, 2, false, false);
    let leased = home_backup_schedule_starts(HomeBackupScheduleState::Active, 1, 1, true, false);
    let capturing = home_backup_schedule_starts(HomeBackupScheduleState::Active, 1, 1, false, true);
    assert(new && !retiring && !changed && !claimed && !leased && !capturing); // checks home_backup_schedule_start_rule with check_schedule_start in home_backup_store::only_a_schedule_at_its_start_is_stored
}

fn check_commit_error(error: u64) {
    let committed = home_backup_commit_error(&CommitResolution::<u64>::Committed);
    let retried = home_backup_commit_error(&CommitResolution::Retry(error));
    let unknown = home_backup_commit_error(&CommitResolution::Unknown(error));
    let failed = home_backup_commit_error(&CommitResolution::Failed(error));
    assert(committed is None && retried == Some(HomeBackupError::Conflict));
    assert(unknown == Some(HomeBackupError::CommitUnknown) && failed == Some(HomeBackupError::Unavailable)); // checks home_backup_commit_rule with check_commit_error in home_backup_store::an_unknown_commit_is_not_a_conflict
}

}

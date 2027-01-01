//! Decisions of the Home Backup store around its transactions.

use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::home_backup::{HomeBackupError, HomeBackupScheduleState};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("store_rules_spec.rs");

// Rule — Only a schedule at its start may be stored: active, first revision and fence, no lease and no capture.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_schedule_start_rule(state, revision, next_fence, leased, capturing, allowed)
))]
pub fn home_backup_schedule_starts(
    state: HomeBackupScheduleState,
    revision: u64,
    next_fence: u64,
    leased: bool,
    capturing: bool,
) -> bool {
    matches!(state, HomeBackupScheduleState::Active)
        && revision == 1
        && next_fence == 1
        && !leased
        && !capturing
}

// Rule — Only a confirmed commit succeeds. An unknown result is never reported as a conflict, because the step may be stored.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures home_backup_commit_rule(outcome, error)))]
pub fn home_backup_commit_error<E>(outcome: &CommitResolution<E>) -> Option<HomeBackupError> {
    match outcome {
        CommitResolution::Committed => None,
        CommitResolution::Retry(_) => Some(HomeBackupError::Conflict),
        CommitResolution::Unknown(_) => Some(HomeBackupError::CommitUnknown),
        CommitResolution::Failed(_) => Some(HomeBackupError::Unavailable),
    }
}

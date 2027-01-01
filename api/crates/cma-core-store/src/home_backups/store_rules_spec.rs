verus! {

pub open spec fn home_backup_schedule_start_rule(
    state: HomeBackupScheduleState, revision: u64, next_fence: u64, leased: bool, capturing: bool, allowed: bool,
) -> bool {
    allowed == (state is Active && revision == 1 && next_fence == 1 && !leased && !capturing)
}

pub open spec fn home_backup_commit_rule<E>(outcome: &CommitResolution<E>, error: Option<HomeBackupError>) -> bool {
    match outcome {
        CommitResolution::Committed => error is None,
        CommitResolution::Retry(_) => error == Some(HomeBackupError::Conflict),
        CommitResolution::Unknown(_) => error == Some(HomeBackupError::CommitUnknown),
        CommitResolution::Failed(_) => error == Some(HomeBackupError::Unavailable),
    }
}

}

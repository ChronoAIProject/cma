verus! {

pub open spec fn workspace_failure_action_rule(retryable: bool, custody_deferred: bool, result: WorkspaceFailureAction) -> bool {
    match result {
        WorkspaceFailureAction::Settle => !retryable,
        WorkspaceFailureAction::Retry => retryable && !custody_deferred,
        WorkspaceFailureAction::WaitForCustody => retryable && custody_deferred,
    }
}

pub open spec fn repository_failure_generation_rule(initial: bool, repository: bool, retryable: bool, failure_class: &str, recorded: Option<u64>, current: u64, result: Option<u64>) -> bool {
    let repository_errors = set![
        "repository_connection_required"@,
        "repository_unavailable"@,
        "repository_ref_not_found"@,
        "repository_archive_unavailable"@,
        "repository_source_invalid"@,
    ];
    let may_attach = (initial, repository, retryable) == (true, true, false)
        && repository_errors.contains(failure_class@)
        && recorded == Some(current);
    match result {
        Some(generation) => may_attach && generation == current,
        None => !may_attach,
    }
}

pub open spec fn workspace_failure_attempt_rule(preparing: bool, recovery: bool, recorded: Option<(bool, bool)>, result: WorkspaceFailureAttempt) -> bool {
    match result {
        WorkspaceFailureAttempt::NoWitness => !(preparing && recovery),
        WorkspaceFailureAttempt::RecordFailure => preparing && recovery && recorded == Some((false, false)),
        WorkspaceFailureAttempt::Conflict => preparing && recovery && recorded != Some((false, false)),
    }
}

pub open spec fn workspace_retry_revision_rule(previous: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => next as int == previous as int + 1,
        None => previous == u64::MAX,
    }
}

}

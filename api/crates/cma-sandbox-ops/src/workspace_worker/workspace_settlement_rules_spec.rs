verus! {

pub open spec fn workspace_failure_action_rule(retryable: bool, custody_deferred: bool, result: WorkspaceFailureAction) -> bool {
    match result {
        WorkspaceFailureAction::Settle => !retryable,
        WorkspaceFailureAction::Retry => retryable && !custody_deferred,
        WorkspaceFailureAction::WaitForCustody => retryable && custody_deferred,
    }
}

pub open spec fn repository_failure_generation_rule(preparation: RepositoryPreparation<'_>, retryable: bool, failure_class: &str, recorded: Option<u64>, current: u64, result: Option<u64>) -> bool {
    let repository_errors = set![
        "repository_connection_required"@,
        "repository_unavailable"@,
        "repository_ref_not_found"@,
        "repository_archive_unavailable"@,
        "repository_source_invalid"@,
    ];
    let snapshot = preparation.source == RepositoryPreparationSource::RepositorySnapshot
        || preparation.source == RepositoryPreparationSource::PublicRepositorySnapshot;
    let initial = preparation.status == WorkspaceStatus::Preparing
        && preparation.resolved_commit.is_none()
        && !preparation.has_recovery;
    let may_attach = initial && snapshot && !retryable && repository_errors.contains(failure_class@)
        && recorded == Some(current);
    match result {
        Some(generation) => may_attach && generation == current,
        None => !may_attach,
    }
}

pub open spec fn workspace_failure_attempt_rule(status: WorkspaceStatus, attempts: Option<usize>, result: WorkspaceFailureAttempt) -> bool {
    let eligible = status == WorkspaceStatus::Preparing;
    match result {
        WorkspaceFailureAttempt::NoWitness => !eligible || attempts.is_none(),
        WorkspaceFailureAttempt::Conflict => eligible && attempts == Some(0usize),
        WorkspaceFailureAttempt::InspectLast(index) => eligible && attempts.is_some()
            && index as int + 1 == attempts.unwrap() as int,
    }
}

pub open spec fn workspace_attempt_pending_rule<Failure, Completion>(
    failed: Option<&Failure>, completed: Option<&Completion>, result: bool,
) -> bool {
    result == (failed.is_none() && completed.is_none())
}

pub open spec fn workspace_retry_revision_rule(previous: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => next as int == previous as int + 1,
        None => previous == u64::MAX,
    }
}

}

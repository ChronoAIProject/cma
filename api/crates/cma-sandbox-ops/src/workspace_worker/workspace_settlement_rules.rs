#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_settlement_rules_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceFailureAction {
    Retry,
    WaitForCustody,
    Settle,
}

// Rule — CLAUDE.md §5, The database is the only authority. Retryable work remains admitted. Custody deferral changes only its retry delay, and only when another attempt is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_failure_action_rule(retryable, custody_deferred, result)))]
pub fn workspace_failure_action(retryable: bool, custody_deferred: bool) -> WorkspaceFailureAction {
    match (retryable, custody_deferred) {
        (false, _) => WorkspaceFailureAction::Settle,
        (true, false) => WorkspaceFailureAction::Retry,
        (true, true) => WorkspaceFailureAction::WaitForCustody,
    }
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Terminal repository preparation may carry runtime evidence only for the initial repository Workspace and the current durable runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_failure_generation_rule(initial, repository, retryable, failure_class, recorded, current, result)))]
pub fn repository_failure_generation(
    initial: bool,
    repository: bool,
    retryable: bool,
    failure_class: &str,
    recorded: Option<u64>,
    current: u64,
) -> Option<u64> {
    if initial
        && repository
        && !retryable
        && (failure_class == "repository_connection_required"
            || failure_class == "repository_unavailable"
            || failure_class == "repository_ref_not_found"
            || failure_class == "repository_archive_unavailable"
            || failure_class == "repository_source_invalid")
        && recorded == Some(current)
    {
        Some(current)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceFailureAttempt {
    NoWitness,
    RecordFailure,
    Conflict,
}

// Rule — CLAUDE.md §5, The database is the only authority. A terminal preparation failure may settle only the last, still-unsettled recovery attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_failure_attempt_rule(preparing, recovery, recorded, result)))]
pub fn workspace_failure_attempt(
    preparing: bool,
    recovery: bool,
    recorded: Option<(bool, bool)>,
) -> WorkspaceFailureAttempt {
    if !preparing || !recovery {
        WorkspaceFailureAttempt::NoWitness
    } else if recorded == Some((false, false)) {
        WorkspaceFailureAttempt::RecordFailure
    } else {
        WorkspaceFailureAttempt::Conflict
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Publish a rescheduled Workspace at exactly the next revision, refusing overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_retry_revision_rule(previous, result)))]
pub fn workspace_retry_revision(previous: u64) -> Option<u64> {
    previous.checked_add(1)
}

use cma_sandbox_domain::status::WorkspaceStatus;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RepositoryPreparationSource {
    RepositorySnapshot,
    PublicRepositorySnapshot,
    GitRepository,
    Empty,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RepositoryPreparation<'a> {
    pub status: WorkspaceStatus,
    pub source: RepositoryPreparationSource,
    pub resolved_commit: Option<&'a str>,
    pub has_recovery: bool,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Terminal repository evidence belongs to an initial repository snapshot and the current recorded runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_failure_generation_rule(preparation, retryable, failure_class, recorded, current, result)))]
pub fn repository_failure_generation(
    preparation: RepositoryPreparation<'_>,
    retryable: bool,
    failure_class: &str,
    recorded: Option<u64>,
    current: u64,
) -> Option<u64> {
    if matches!(preparation.status, WorkspaceStatus::Preparing)
        && preparation.resolved_commit.is_none()
        && !preparation.has_recovery
        && matches!(
            preparation.source,
            RepositoryPreparationSource::RepositorySnapshot
                | RepositoryPreparationSource::PublicRepositorySnapshot
        )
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
    InspectLast(usize),
    Conflict,
}

// Rule — An eligible recovery can supply only its last recorded attempt as a terminal failure witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_failure_attempt_rule(status, attempts, result)))]
pub fn workspace_failure_attempt(
    status: WorkspaceStatus,
    attempts: Option<usize>,
) -> WorkspaceFailureAttempt {
    if !matches!(status, WorkspaceStatus::Preparing) {
        return WorkspaceFailureAttempt::NoWitness;
    }
    match attempts {
        None => WorkspaceFailureAttempt::NoWitness,
        Some(0) => WorkspaceFailureAttempt::Conflict,
        Some(count) => WorkspaceFailureAttempt::InspectLast(count - 1),
    }
}

// Rule — Preserve a completed attempt or its previously recorded failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_attempt_pending_rule(failed, completed, result)))]
pub fn workspace_attempt_pending<Failure, Completion>(
    failed: Option<&Failure>,
    completed: Option<&Completion>,
) -> bool {
    failed.is_none() && completed.is_none()
}

// Rule — CLAUDE.md §5, The database is the only authority. Publish a rescheduled Workspace at exactly the next revision, refusing overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_retry_revision_rule(previous, result)))]
pub fn workspace_retry_revision(previous: u64) -> Option<u64> {
    previous.checked_add(1)
}

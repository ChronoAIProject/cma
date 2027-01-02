//! Approved row and event disposition for an ordinary Workspace publication.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::WorkspaceStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_publication_spec.rs");

/// Immutable Workspace coordinates used by the publication transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspacePublicationFields<'a> {
    pub id: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CreateWorkspaceEffect<'a> {
    Ready(WorkspacePublicationFields<'a>),
    Discard,
}

/// The admitted creation publication and whether its executing deadline remains a guard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateWorkspacePublication {
    Conflict,
    Ready,
    Discard,
}

// Rule — Only a Preparing Workspace under CreateWorkspace custody can publish. Ready requires the exact immutable candidate and a strictly live executing deadline; confirmed discard retains the admitted Workspace even after that deadline. Both require the exact parent and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures create_workspace_publication_result(status, lease, now, claimed, parent_id, parent_owner, effect, plan)))]
pub fn create_workspace_publication(
    status: WorkspaceStatus,
    lease: &ActiveOpLease,
    now: i64,
    claimed: WorkspacePublicationFields<'_>,
    parent_id: &str,
    parent_owner: &str,
    effect: CreateWorkspaceEffect<'_>,
) -> CreateWorkspacePublication {
    let lease = lease.observe();
    if !matches!(status, WorkspaceStatus::Preparing)
        || !matches!(lease.kind, MajorOpKind::CreateWorkspace)
        || claimed.sandbox != parent_id
        || claimed.owner != parent_owner
    {
        return CreateWorkspacePublication::Conflict;
    }
    match effect {
        CreateWorkspaceEffect::Ready(candidate) => {
            if !matches!(lease.phase, OpExecPhase::Executing)
                || now >= lease.deadline_ms
                || claimed.id != candidate.id
                || claimed.sandbox != candidate.sandbox
                || claimed.owner != candidate.owner
                || claimed.name != candidate.name
                || claimed.path != candidate.path
                || claimed.revision != candidate.revision
            {
                CreateWorkspacePublication::Conflict
            } else {
                CreateWorkspacePublication::Ready
            }
        }
        CreateWorkspaceEffect::Discard => CreateWorkspacePublication::Discard,
    }
}

/// The exact event to append after a successful terminal row write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceTerminalEvent<C, F> {
    Ready(C),
    Failed(F),
    Removed,
    MissingCommit,
}

// Rule — A Ready row needs its resolved commit and publishes exactly that value. Otherwise a recorded failure publishes exactly that failure, and only a row without one publishes Removed.
#[cfg_attr(verus_keep_ghost, verus_spec(event => ensures workspace_terminal_event_result(terminal, commit, failure, event)))]
pub fn workspace_terminal_event<C, F>(
    terminal: WorkspaceStatus,
    commit: Option<C>,
    failure: Option<F>,
) -> WorkspaceTerminalEvent<C, F> {
    if matches!(terminal, WorkspaceStatus::Ready) {
        return match commit {
            Some(commit) => WorkspaceTerminalEvent::Ready(commit),
            None => WorkspaceTerminalEvent::MissingCommit,
        };
    }
    match failure {
        Some(failure) => WorkspaceTerminalEvent::Failed(failure),
        None => WorkspaceTerminalEvent::Removed,
    }
}

/// Transaction outcome before the majority readback of an unknown commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceCommitObservation<E> {
    Committed,
    Unknown(E),
    Retry(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceReceiptLeaseField {
    Numbered,
    Discarded,
}

/// Exact terminal identity to read under majority read concern.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceCommitLookup<'a> {
    pub workspace: &'a str,
    pub status: WorkspaceStatus,
    pub field: WorkspaceReceiptLeaseField,
    pub operation: &'a str,
    pub fence: u64,
    pub member: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceCommitAction<'a, E> {
    Committed,
    ReadBack(WorkspaceCommitLookup<'a>, E),
    Unavailable(E),
}

// Rule — Only unknown commit requests majority readback under the exact terminal and numbered receipt identity. Discard uses the retained lease witness. Retry or failure preserves its original error without accepting publication.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_commit_action_result(workspace, terminal, lease, observed, action)))]
pub fn workspace_commit_action<'a, E>(
    workspace: &'a str,
    terminal: WorkspaceStatus,
    lease: &'a ActiveOpLease,
    observed: WorkspaceCommitObservation<E>,
) -> WorkspaceCommitAction<'a, E> {
    match observed {
        WorkspaceCommitObservation::Committed => WorkspaceCommitAction::Committed,
        WorkspaceCommitObservation::Unknown(error) => {
            let lease = lease.observe();
            WorkspaceCommitAction::ReadBack(
                WorkspaceCommitLookup {
                    workspace,
                    status: terminal,
                    field: if matches!(terminal, WorkspaceStatus::Failed) {
                        WorkspaceReceiptLeaseField::Discarded
                    } else {
                        WorkspaceReceiptLeaseField::Numbered
                    },
                    operation: lease.id,
                    fence: lease.fence,
                    member: lease.owner,
                },
                error,
            )
        }
        WorkspaceCommitObservation::Retry(error) | WorkspaceCommitObservation::Failed(error) => {
            WorkspaceCommitAction::Unavailable(error)
        }
    }
}

// Rule — An unknown transaction is confirmed only when the majority readback equals the entire intended terminal Workspace; otherwise retain the original commit error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_commit_confirmation_result(exact_readback, error, result)))]
pub fn workspace_commit_confirmation<E>(exact_readback: bool, error: E) -> Result<(), E> {
    if exact_readback {
        Ok(())
    } else {
        Err(error)
    }
}

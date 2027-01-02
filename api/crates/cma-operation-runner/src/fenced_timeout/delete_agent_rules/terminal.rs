//! Shared Worktree publication after Agent Delete finality.

use cma_sandbox_domain::status::WorktreeStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("terminal_spec.rs");

/// The Worktree write and event that must precede the Agent Deleted event.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteWorktreePublication {
    AlreadyRemoved,
    RevisionExhausted,
    Remove { revision: u64 },
}

/// Rule — Increment and remove a Worktree once. An already Removed Worktree needs
/// neither a new revision nor another Worktree Removed event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delete_worktree_publication_result(status, revision, result)))]
pub fn delete_worktree_publication(
    status: WorktreeStatus,
    revision: u64,
) -> DeleteWorktreePublication {
    if matches!(status, WorktreeStatus::Removed) {
        DeleteWorktreePublication::AlreadyRemoved
    } else {
        match revision.checked_add(1) {
            Some(revision) => DeleteWorktreePublication::Remove { revision },
            None => DeleteWorktreePublication::RevisionExhausted,
        }
    }
}

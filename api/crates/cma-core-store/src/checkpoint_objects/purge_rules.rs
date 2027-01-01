//! Which checkpoint archives a purge may retire, delete or only fence.

use super::model_rules::CHECKPOINT_ARCHIVE_PUBLISHED;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("purge_rules_spec.rs");

/// Rule — Only a Sandbox whose retirement archive is still unfinished holds its checkpoints. A missing Sandbox holds none.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures checkpoint_archive_held_rule(pending, held)))]
pub fn checkpoint_archive_held(pending: Option<bool>) -> bool {
    matches!(pending, Some(true))
}

/// The state change that stops a late publisher before the object is deleted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointCleanupClaim<'a> {
    pub id: &'a str,
    pub from: [&'static str; 2],
    pub to: &'static str,
}

/// Rule — A cleanup claims an abandoned or deleting archive. It never claims a published archive or one that an unfinished retirement archive holds.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures checkpoint_cleanup_start_rule(pending, state, id, claim)))]
pub fn checkpoint_cleanup_start(
    pending: Option<bool>,
    state: u8,
    id: &str,
) -> Option<CheckpointCleanupClaim<'_>> {
    if checkpoint_archive_held(pending) || state == CHECKPOINT_ARCHIVE_PUBLISHED {
        return None;
    }
    Some(CheckpointCleanupClaim {
        id,
        from: ["uploading", "deleting"],
        to: "deleting",
    })
}

/// What the current Sandbox row says about work that may still need a checkpoint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetiredSandbox<'a> {
    pub archive_pending: bool,
    pub id: &'a str,
    pub status: SandboxStatus,
    pub runtime: bool,
    pub provision: bool,
    pub operation: Option<MajorOpKind>,
    pub capture: bool,
}

/// Rule — Checkpoints retire only with the exact retired Sandbox that has no runtime, no provision, no capture, no unfinished retirement archive and no operation other than its own retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures checkpoint_retirement_allowed_rule(sandbox, requested, allowed)))]
pub fn checkpoint_retirement_allowed(sandbox: RetiredSandbox<'_>, requested: &str) -> bool {
    !sandbox.archive_pending
        && sandbox.id == requested
        && matches!(sandbox.status, SandboxStatus::Retired)
        && !sandbox.runtime
        && !sandbox.provision
        && matches!(sandbox.operation, None | Some(MajorOpKind::RetireSandbox))
        && !sandbox.capture
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointCleanupEnd {
    /// Keep the deletion fence, because the same object key can be written again.
    Fence,
    Remove,
}

/// Rule — The record of a deleted archive goes away unless its key can be written again. That is so for every snapshot export, and for an unconfirmed upload while the deletion is not final.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures checkpoint_cleanup_end_rule(snapshot, confirmed, permanent, end)))]
pub fn checkpoint_cleanup_end(
    snapshot: bool,
    confirmed: bool,
    permanent: bool,
) -> CheckpointCleanupEnd {
    if snapshot || (!confirmed && !permanent) {
        CheckpointCleanupEnd::Fence
    } else {
        CheckpointCleanupEnd::Remove
    }
}

/// Rule — A retained fence is settled at once only when the deletion is already final.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures checkpoint_fence_settles_rule(retained, permanent, settles)))]
pub fn checkpoint_fence_settles(retained: bool, permanent: bool) -> bool {
    retained && permanent
}

/// The state changes of all archives of one retired Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxArchiveRetirement {
    pub receipt: &'static str,
    pub published: &'static str,
    pub uploading: &'static str,
    pub to: &'static str,
}

/// Rule — Retirement drops shared receipts and hands published and uploading archives to deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(change => ensures checkpoint_sandbox_retirement_rule(change)))]
pub fn checkpoint_sandbox_retirement() -> SandboxArchiveRetirement {
    SandboxArchiveRetirement {
        receipt: "shared_receipt",
        published: "published",
        uploading: "uploading",
        to: "deleting",
    }
}

/// Order and size of one page of archives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointArchivePage {
    pub order: [(&'static str, i32); 2],
    pub limit: i64,
}

/// Rule — A page holds at most 64 archives, the earliest cleanup first.
#[cfg_attr(verus_keep_ghost, verus_spec(page => ensures checkpoint_archive_page_rule(page)))]
pub fn checkpoint_archive_page() -> CheckpointArchivePage {
    CheckpointArchivePage {
        order: [("cleanup_after", 1), ("_id", 1)],
        limit: 64,
    }
}

/// The archives whose cleanup time has come.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DueCheckpointCleanup<T> {
    pub states: [&'static str; 2],
    pub comparison: &'static str,
    pub through: T,
}

/// Rule — A cleanup reads only uploading and deleting archives whose time has come.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures due_checkpoint_cleanup_rule(now, due)))]
pub fn due_checkpoint_cleanup<T>(now: T) -> DueCheckpointCleanup<T> {
    DueCheckpointCleanup {
        states: ["uploading", "deleting"],
        comparison: "$lte",
        through: now,
    }
}

/// Rule — A purge touches only archives of its own Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures checkpoint_purge_owner_rule(stored, sandbox, own)))]
pub fn checkpoint_purge_owner_matches(stored: &str, sandbox: &str) -> bool {
    stored == sandbox
}

/// Rule — A purge is complete only when no archive record of the Sandbox is left.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures checkpoint_purge_complete_rule(manifest_left, complete)))]
pub fn checkpoint_purge_complete(manifest_left: bool) -> bool {
    !manifest_left
}

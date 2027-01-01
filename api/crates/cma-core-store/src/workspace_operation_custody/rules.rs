//! Decide which numbered lease holds a Workspace operation and when its removal is settled.

use cma_kit_mongo::guarded::TransitionOutcome;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The numbered lease of a row or of the worker that acquired it, without its expiry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NumberedLease<'a> {
    pub operation: &'a str,
    pub kind: MajorOpKind,
    pub owner: &'a str,
    pub fence: u64,
    /// The fence of the first admission.
    pub origin: u64,
}

/// The Sandbox and the Workspace of a removal without a runtime, and its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct OfflineRemoval<'a> {
    pub parent: &'a str,
    pub parent_owner: &'a str,
    pub parent_status: SandboxStatus,
    pub parent_runtime: Option<&'a str>,
    /// The Sandbox and the owner that the Workspace names.
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub status: WorkspaceStatus,
    pub kind: MajorOpKind,
}

// Rule — A stored lease counts only for the expected operation, with an ID, an owner and a first fence that its fence has reached.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures stored_lease_rule(lease, expected, valid)))]
pub fn stored_lease_is_valid(lease: NumberedLease<'_>, expected: MajorOpKind) -> bool {
    lease.kind as u8 == expected as u8
        && !lease.operation.is_empty()
        && !lease.owner.is_empty()
        && lease.origin > 0
        && lease.origin <= lease.fence
}

// Rule — A worker goes on only under the lease that it acquired. A later expiry is the same lease.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures acquired_lease_rule(stored, acquired, same)))]
pub fn lease_is_the_acquired_one(stored: NumberedLease<'_>, acquired: NumberedLease<'_>) -> bool {
    stored.operation == acquired.operation
        && stored.kind as u8 == acquired.kind as u8
        && stored.owner == acquired.owner
        && stored.fence == acquired.fence
        && stored.origin == acquired.origin
}

// Rule — Work without a numbered lease is claimed only when nobody has begun to prepare the Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(claimable => ensures claimable_operation_rule(lease, unclaimed, claimable)))]
pub fn operation_can_be_claimed(lease: Option<()>, unclaimed: bool) -> bool {
    lease.is_some() || unclaimed
}

// Rule — Only the removal operation settles a Workspace, and only one under removal.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures removal_settlement_rule(status, kind, settles)))]
pub fn removal_can_settle(status: WorkspaceStatus, kind: MajorOpKind) -> bool {
    matches!(status, WorkspaceStatus::Removing) && matches!(kind, MajorOpKind::RemoveWorkspace)
}

// Rule — Without a runtime only a Workspace under removal is settled, under the Paused Sandbox that it names and for its owner.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures offline_settlement_rule(removal, settles)))]
pub fn offline_removal_can_settle(removal: OfflineRemoval<'_>) -> bool {
    matches!(removal.parent_status, SandboxStatus::Paused)
        && removal.parent_runtime.is_none()
        && removal.sandbox == removal.parent
        && removal.owner == removal.parent_owner
        && matches!(removal.status, WorkspaceStatus::Removing)
        && matches!(removal.kind, MajorOpKind::RemoveWorkspace)
}

// Rule — A directory is removed only at the path that belongs to a valid name.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures removal_directory_rule(name_is_valid, path, expected, admitted)))]
pub fn directory_is_admitted(name_is_valid: bool, path: &str, expected: &str) -> bool {
    name_is_valid && path == expected
}

// Rule — The first lease of an operation ends at its admission, so any member can claim the work from then on.
#[cfg_attr(verus_keep_ghost, verus_spec(until => ensures initial_lease_rule(admitted_at_ms, until)))]
pub fn initial_lease_end(admitted_at_ms: i64) -> i64 {
    admitted_at_ms
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RemovalWrite<E> {
    Applied,
    Conflict,
    Failed(E),
}

// Rule — A removal reports success only for an applied write. Both failed comparisons conflict and a write error keeps its value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_write_answer_rule(write, result)))]
pub fn removal_write_answer<E>(write: Result<TransitionOutcome, E>) -> RemovalWrite<E> {
    match write {
        Ok(TransitionOutcome::Applied) => RemovalWrite::Applied,
        Ok(TransitionOutcome::Superseded | TransitionOutcome::StaleFence) => RemovalWrite::Conflict,
        Err(error) => RemovalWrite::Failed(error),
    }
}

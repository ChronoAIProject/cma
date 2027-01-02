//! Decide whether a Workspace removal may start or go on and who settles it.

use cma_sandbox_domain::lease::OpExecPhase;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What one caller asks of the stored Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemovalRequest {
    /// The Workspace belongs to another owner.
    Unknown,
    /// The caller's claim no longer names the removal that is under way.
    Superseded,
    Removed,
    /// An admitted removal goes on.
    Continues,
    /// A new removal starts.
    Starts,
}

/// The fields of the Sandbox that refuse a removal in every state of the Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RemovalParent<'a> {
    pub owner: &'a str,
    pub status: SandboxStatus,
    /// The checkpoint capture that is under way.
    pub capture: Option<&'a str>,
}

/// What a Retired Sandbox still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetiredParent<'a> {
    pub retired_at: Option<&'a str>,
    pub runtime: Option<&'a str>,
    /// The fence of the operation that still owns work.
    pub operation: Option<u64>,
    /// The runtime generation that a Revive reserved.
    pub reserved: Option<u64>,
    pub archive_pending: bool,
    /// The Sandbox aggregate accepts its own record.
    pub valid: bool,
}

/// Who removes the directory of the Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemovalRoute {
    /// The runtime of the Sandbox.
    Runtime,
    /// Nobody. The Retired Sandbox has no home left.
    Retired,
    /// The next start of the Sandbox, under the fence of its pause.
    Offline(u64),
    /// The admitted removal waits for the runtime.
    Waits,
    /// A new removal is refused while the Sandbox is Paused.
    Paused,
}

// Rule — Only the owner removes a Workspace. A worker goes on only with the removal that its claim still names.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures removal_request_rule(owner, caller, status, claim_matches, request)))]
pub fn removal_request(
    owner: &str,
    caller: &str,
    status: WorkspaceStatus,
    claim_matches: Option<bool>,
) -> RemovalRequest {
    if owner != caller {
        return RemovalRequest::Unknown;
    }
    match (status, claim_matches) {
        (WorkspaceStatus::Removing, None | Some(true)) => RemovalRequest::Continues,
        (_, Some(_)) => RemovalRequest::Superseded,
        (WorkspaceStatus::Removed, None) => RemovalRequest::Removed,
        (_, None) => RemovalRequest::Starts,
    }
}

// Rule — An admitted removal is left to the runtime unless the stored Sandbox is Paused or Retired.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures removal_runtime_rule(request, parent, left)))]
pub fn removal_is_left_to_the_runtime(request: RemovalRequest, parent: Option<&str>) -> bool {
    let offline = match parent {
        Some(status) => status == "paused" || status == "retired",
        None => false,
    };
    matches!(request, RemovalRequest::Continues) && !offline
}

// Rule — The Sandbox belongs to the same owner and is neither capturing a checkpoint nor pausing nor rotating.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures removal_parent_rule(parent, owner, accepted)))]
pub fn parent_accepts_removal(parent: RemovalParent<'_>, owner: &str) -> bool {
    parent.owner == owner
        && parent.capture.is_none()
        && !matches!(
            parent.status,
            SandboxStatus::Pausing | SandboxStatus::Rotating
        )
}

// Rule — An admitted removal keeps exactly the children that it was admitted with.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures removal_children_rule(request, matches_admitted, kept)))]
pub fn removal_keeps_its_children(request: RemovalRequest, matches_admitted: bool) -> bool {
    matches_admitted || !matches!(request, RemovalRequest::Continues)
}

// Rule — Under a Retired Sandbox a removal needs final children and a Sandbox with nothing left to run or archive.
#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures removal_retired_rule(status, children_final, parent, closed)))]
pub fn retired_parent_is_closed(
    status: SandboxStatus,
    children_final: bool,
    parent: RetiredParent<'_>,
) -> bool {
    !matches!(status, SandboxStatus::Retired)
        || children_final
            && parent.retired_at.is_some()
            && parent.runtime.is_none()
            && parent.operation.is_none()
            && parent.reserved.is_none()
            && !parent.archive_pending
            && parent.valid
}

// Rule — A Paused Sandbox settles a removal only under its pause fence and with children that need no runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures removal_route_rule(request, status, pause_fence, children_settle, route)))]
pub fn removal_route(
    request: RemovalRequest,
    status: SandboxStatus,
    pause_fence: Option<u64>,
    children_settle: bool,
) -> RemovalRoute {
    match status {
        SandboxStatus::Retired => RemovalRoute::Retired,
        SandboxStatus::Paused => match (pause_fence, request) {
            (Some(fence), _) if children_settle => RemovalRoute::Offline(fence),
            (_, RemovalRequest::Continues) => RemovalRoute::Waits,
            _ => RemovalRoute::Paused,
        },
        _ => RemovalRoute::Runtime,
    }
}

// Rule — An admitted removal needs its numbered lease. Live children of a Paused Sandbox are settled only while that lease executes.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures removal_lease_rule(request, route, children_final, phase, waits)))]
pub fn admitted_removal_waits(
    request: RemovalRequest,
    route: RemovalRoute,
    children_final: bool,
    phase: Option<OpExecPhase>,
) -> bool {
    matches!(request, RemovalRequest::Continues)
        && match phase {
            None => true,
            Some(OpExecPhase::Executing) => false,
            Some(OpExecPhase::FencingRollback) => {
                matches!(route, RemovalRoute::Offline(_)) && !children_final
            }
        }
}

// Rule — Only the offline route also needs a Sandbox without a cleanup and without a native retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(gated => ensures offline_gates_rule(route, gated)))]
pub fn parent_has_offline_gates(route: RemovalRoute) -> bool {
    matches!(route, RemovalRoute::Offline(_))
}

/// One condition on the stored Workspace that a removal locks.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemovalLockTerm {
    Id,
    Sandbox,
    Owner,
    Version,
    /// The row has no field of this name.
    Absent(&'static str),
    Revision,
}

// Rule — A removal locks only the Workspace that was read, at its revision and without a cleanup of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures removal_lock_rule(terms)))]
pub fn removal_lock_terms() -> [RemovalLockTerm; 7] {
    [
        RemovalLockTerm::Id,
        RemovalLockTerm::Sandbox,
        RemovalLockTerm::Owner,
        RemovalLockTerm::Version,
        RemovalLockTerm::Absent("channel_reuse_cleanup_execution"),
        RemovalLockTerm::Absent("owned_workspace_cleanup_admission_v1"),
        RemovalLockTerm::Revision,
    ]
}

// Rule — Select the worker reader when this call came from the current claim.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures claimed_removal_reader_result(claimed, selected)))]
pub fn use_claimed_removal_reader<T>(claimed: &Option<T>) -> bool {
    claimed.is_some()
}

//! Bind removal finality to the exact runtime request.

use crate::fenced_timeout::rollback_phase;
use cma_runtime_wire::fenced::{ReplyEvidence, RequestIdentity};
use cma_runtime_wire::wire::v4::{
    RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("removal_spec.rs");

/// Rule — Only a Removing Workspace with a RemoveWorkspace lease can issue a removal request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_request_result(status, kind, result)))]
pub fn removal_request_allowed(status: WorkspaceStatus, kind: MajorOpKind) -> bool {
    matches!(status, WorkspaceStatus::Removing) && matches!(kind, MajorOpKind::RemoveWorkspace)
}

/// Rule — Offline removal requires a Paused or Retired parent under the Workspace owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures offline_removal_result(status, parent_owner, workspace_owner, result)))]
pub fn offline_removal_allowed(
    status: SandboxStatus,
    parent_owner: &str,
    workspace_owner: &str,
) -> bool {
    matches!(status, SandboxStatus::Paused | SandboxStatus::Retired)
        && parent_owner == workspace_owner
}

// Rule — A removal receipt must name the exact requested operation and Workspace under the request's authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_receipt_result(&request, &reply, result)))]
pub fn removal_receipt_matches<S>(
    request: RequestIdentity<'_, RemoveWorkspacePayloadWithSlots<S>>,
    reply: ReplyEvidence<'_, RemoveWorkspaceReceipt>,
) -> bool {
    let (expected_fence, expected) = request.parts();
    let (observed_fence, observed) = reply.parts();
    observed_fence == expected_fence
        && observed.rt_op_id == expected.rt_op_id
        && observed.workspace_id == expected.workspace_id
}

/// Rule — Only a fencing rollback may use the five-second finality probe.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_finality_budget_result(phase, result)))]
pub fn removal_finality_budget_ms(phase: OpExecPhase) -> Option<u64> {
    if rollback_phase(phase) {
        Some(5_000)
    } else {
        None
    }
}

/// Failure returned by the runtime adapter after the send attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalSendFailure<Error> {
    StaleFence,
    Unavailable(Error),
}

/// Settlement permitted by the actual response to the pinned request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RemovalPublication<Error> {
    Conflict,
    TryOffline(Error),
    Publish,
}

/// Rule — Publish only the exact removal receipt. Stale fences and mismatched receipts conflict, and unavailable sends retain their exact error for offline settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_publication_result(&request, &observed, &result)))]
pub fn classify_removal_reply<S, Error>(
    request: RequestIdentity<'_, RemoveWorkspacePayloadWithSlots<S>>,
    observed: Result<ReplyEvidence<'_, RemoveWorkspaceReceipt>, RemovalSendFailure<Error>>,
) -> RemovalPublication<Error> {
    match observed {
        Ok(reply) => {
            if removal_receipt_matches(request, reply) {
                RemovalPublication::Publish
            } else {
                RemovalPublication::Conflict
            }
        }
        Err(RemovalSendFailure::StaleFence) => RemovalPublication::Conflict,
        Err(RemovalSendFailure::Unavailable(error)) => RemovalPublication::TryOffline(error),
    }
}

/// The Workspace, Sandbox and owner that a removal child belongs to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RemovalChildScope<'a> {
    pub workspace_id: &'a str,
    pub sandbox_id: &'a str,
    pub owner: &'a str,
}

// Rule — Every removal child must belong to this exact Workspace, Sandbox and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_scope_result(workspace, child, result)))]
pub fn removal_child_belongs(
    workspace: RemovalChildScope<'_>,
    child: RemovalChildScope<'_>,
) -> bool {
    child.workspace_id == workspace.workspace_id
        && child.sandbox_id == workspace.sandbox_id
        && child.owner == workspace.owner
}

/// Fields that can keep a Deleted Agent from being settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ChildDeleteState {
    pub deleted: bool,
    pub has_operation: bool,
    pub has_requested_stop: bool,
    pub has_active_turn: bool,
    pub work_settled: bool,
}

// Rule — A terminal child has reached Deleted and has no remaining operation, stop request, active turn or unsettled work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settled_child_result(child, result)))]
pub fn removal_child_is_settled(child: ChildDeleteState) -> bool {
    child.deleted
        && !child.has_operation
        && !child.has_requested_stop
        && !child.has_active_turn
        && child.work_settled
}

/// The exact ordered Agent and Worktree IDs for a Workspace removal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RemovalVictims<'a> {
    pub agents: &'a [&'a str],
    pub worktrees: &'a [&'a str],
}

// Rule — The observed victims must equal the admitted Agent and Worktree sequences separately.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures victim_set_result(admitted, observed, result)))]
pub fn removal_victims_match(admitted: RemovalVictims<'_>, observed: RemovalVictims<'_>) -> bool {
    victim_ids_match(admitted.agents, observed.agents)
        && victim_ids_match(admitted.worktrees, observed.worktrees)
}

// Rule — An ordered victim sequence matches only if it has the same ID at every index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures victim_ids_result(admitted@, observed@, result)))]
fn victim_ids_match(admitted: &[&str], observed: &[&str]) -> bool {
    if admitted.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= admitted.len(), admitted.len() == observed.len(), victim_prefix(admitted@, observed@, index as int), decreases admitted.len() - index))]
    while index < admitted.len() {
        if admitted[index] != observed[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// The next step after checking the admitted victims under current custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalCascade {
    Refuse,
    Terminal,
    WaitForFinality,
    StageChildControls,
}

// Rule — A changed victim set conflicts before any child work. A terminal set can finish during rollback, which otherwise permits waiting only.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_cascade_result(victims_match, children_terminal, fencing_rollback, result)))]
pub fn removal_cascade(
    victims_match: bool,
    children_terminal: bool,
    fencing_rollback: bool,
) -> RemovalCascade {
    if !victims_match {
        RemovalCascade::Refuse
    } else if children_terminal {
        RemovalCascade::Terminal
    } else if fencing_rollback {
        RemovalCascade::WaitForFinality
    } else {
        RemovalCascade::StageChildControls
    }
}

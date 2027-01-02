//! Decisions between the durable observations of one Workspace removal.

use crate::writer::{publication_target_matches, PublicationTarget};
use cma_runtime_wire::fenced::{ReplyEvidence, RequestIdentity};
use cma_runtime_wire::wire::v4::{RemoveWorkspacePayloadWithSlots, RemoveWorkspaceReceipt};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};
use cma_types::content_digest::order::sort_entries;

use crate::removal::{
    removal_child_belongs, removal_receipt_matches, removal_victims_match, RemovalChildScope,
    RemovalVictims,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_rules_spec.rs");

/// What the timed receive observed under the Sandbox owner's custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalReply<'a, E> {
    Receipt(ReplyEvidence<'a, RemoveWorkspaceReceipt>),
    StaleFence,
    Unavailable(E),
}

/// What a receive permits the worker to do next.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalReplyAction<E> {
    Publish,
    Conflict,
    TryOffline(E),
}

/// Rule — Only an exact typed receipt permits publication. Stale custody or
/// changed receipt identity conflicts. An unavailable result keeps its error
/// and permits a fresh offline check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_reply_result(&request, &observed, result)))]
pub fn removal_reply<S, E>(
    request: RequestIdentity<'_, RemoveWorkspacePayloadWithSlots<S>>,
    observed: RemovalReply<'_, E>,
) -> RemovalReplyAction<E> {
    match observed {
        RemovalReply::Receipt(receipt) => {
            if removal_receipt_matches(request, receipt) {
                RemovalReplyAction::Publish
            } else {
                RemovalReplyAction::Conflict
            }
        }
        RemovalReply::StaleFence => RemovalReplyAction::Conflict,
        RemovalReply::Unavailable(error) => RemovalReplyAction::TryOffline(error),
    }
}

/// Rule — The offline writer may be tried for an owned Paused or Retired parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_offline_result(status, parent_owner, workspace_owner, result)))]
pub fn removal_offline_eligible(
    status: SandboxStatus,
    parent_owner: &str,
    workspace_owner: &str,
) -> bool {
    matches!(status, SandboxStatus::Paused | SandboxStatus::Retired)
        && parent_owner == workspace_owner
}

/// The outcome of the current Workspace work authority read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RemovalAuthority {
    Expired,
    ParentChanged,
    Current,
}

/// Evidence read from the parent after the initial offline attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RemovalParent<'a> {
    pub status: SandboxStatus,
    pub owner: &'a str,
    pub capturing: bool,
    pub archive_pending: bool,
}

/// The next step after the parent and work authority observations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalParentAction {
    AuthorityExpired,
    ParentChanged,
    OfflineChildrenPending,
    RuntimeUnavailable,
    Conflict,
    ReadOperation,
}

/// Rule — Current work authority and its parent witness have priority. An
/// owned parent settling offline or pausing gives its specific retry. A
/// pending archive or retirement then blocks all runtime removal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_parent_result(authority, parent, workspace_owner, result)))]
pub fn removal_parent_action(
    authority: RemovalAuthority,
    parent: RemovalParent<'_>,
    workspace_owner: &str,
) -> RemovalParentAction {
    match authority {
        RemovalAuthority::Expired => return RemovalParentAction::AuthorityExpired,
        RemovalAuthority::ParentChanged => return RemovalParentAction::ParentChanged,
        RemovalAuthority::Current => {}
    }
    if parent.owner == workspace_owner && !parent.capturing && !parent.archive_pending {
        match parent.status {
            SandboxStatus::Paused => return RemovalParentAction::OfflineChildrenPending,
            SandboxStatus::Pausing => return RemovalParentAction::RuntimeUnavailable,
            _ => {}
        }
    }
    if parent.archive_pending || matches!(parent.status, SandboxStatus::Retired) {
        RemovalParentAction::Conflict
    } else {
        RemovalParentAction::ReadOperation
    }
}

/// The first budget observation authorizes either fencing, advancing children,
/// or waiting before a runtime is inspected.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalChildrenAction {
    Fence,
    Advance,
    Wait,
}

/// Rule — A failed executing budget precedes all child work. With a
/// usable budget or a rollback claim, only an Active parent advances children.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_children_result(phase, budget, status, result)))]
pub fn removal_children_action<T>(
    phase: OpExecPhase,
    budget: Option<T>,
    status: SandboxStatus,
) -> RemovalChildrenAction {
    if matches!(phase, OpExecPhase::Executing) && budget.is_none() {
        RemovalChildrenAction::Fence
    } else if matches!(status, SandboxStatus::Active) {
        RemovalChildrenAction::Advance
    } else {
        RemovalChildrenAction::Wait
    }
}

/// The budget result after the target pin and a fresh work authority check.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum RemovalSend<T> {
    Fence,
    Forward(T),
    Probe(u64),
}

/// Rule — Rollback probes the original operation under its fixed probe budget.
/// Forward work uses the new clock sample, or fences when that budget failed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_send_result(phase, budget, result)))]
pub fn removal_send_action<T>(phase: OpExecPhase, budget: Option<T>) -> RemovalSend<T> {
    match (phase, budget) {
        (OpExecPhase::FencingRollback, _) => RemovalSend::Probe(5),
        (OpExecPhase::Executing, Some(remaining)) => RemovalSend::Forward(remaining),
        (OpExecPhase::Executing, None) => RemovalSend::Fence,
    }
}

/// Rule — Construct a removal request only for a Removing Workspace with the
/// RemoveWorkspace operation. Check this before collecting provenance or children.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_request_result(status, kind, result)))]
pub fn removal_request_eligible(status: WorkspaceStatus, kind: MajorOpKind) -> bool {
    matches!(status, WorkspaceStatus::Removing) && matches!(kind, MajorOpKind::RemoveWorkspace)
}

/// Rule — Order the exact input by original Agent ID. Accept the inventory only
/// when the ordered roster contains unique IDs and all children belong to this
/// Workspace, Sandbox and owner. Keep each ID paired with its original scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures removal_inventory_result(workspace, old(children)@, final(children)@, result),
))]
pub fn order_removal_children(
    workspace: RemovalChildScope<'_>,
    children: &mut [(&str, RemovalChildScope<'_>)],
) -> bool {
    sort_entries(children);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= children.len(),
        removal_inventory_prefix(workspace, children@, index as int),
        ordered_permutation(old(children)@, children@),
        decreases children.len() - index
    ))]
    while index < children.len() {
        let (id, scope) = children[index];
        if !removal_child_belongs(workspace, scope) || (index > 0 && children[index - 1].0 == id) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!inventory_child_matches(workspace, children@, index as int));
                assert(!removal_inventory_prefix(workspace, children@, children@.len() as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — A pin can use the same admitted Agent sequence only while the
/// current store transaction or lock observes terminal child deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_pin_children_result(admitted, observed, terminal, result)))]
pub fn removal_pin_children(admitted: &[&str], observed: &[&str], terminal: bool) -> bool {
    removal_victims_match(
        RemovalVictims {
            agents: admitted,
            worktrees: &[],
        },
        RemovalVictims {
            agents: observed,
            worktrees: &[],
        },
    ) && terminal
}

/// Rule — Keep an exact prior pin in either phase. A missing pin is writable
/// only in forward execution strictly before the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_pin_target_result(phase, now_ms, deadline_ms, pinned, &target, result)))]
pub fn removal_pin_target(
    phase: OpExecPhase,
    now_ms: i64,
    deadline_ms: i64,
    pinned: Option<PublicationTarget<'_>>,
    target: PublicationTarget<'_>,
) -> bool {
    if pinned.is_none() {
        matches!(phase, OpExecPhase::Executing) && now_ms < deadline_ms
    } else {
        publication_target_matches(pinned, target)
    }
}

/// Rule — Publish a terminal removal only after the applicable deadline and
/// kind guards and the finality check on the exact admitted victims agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_publication_result(kind, phase, now_ms, deadline_ms, terminal, result)))]
pub fn removal_publication_allowed(
    kind: MajorOpKind,
    phase: OpExecPhase,
    now_ms: i64,
    deadline_ms: i64,
    terminal: bool,
) -> bool {
    matches!(kind, MajorOpKind::RemoveWorkspace)
        && (matches!(phase, OpExecPhase::FencingRollback) || now_ms < deadline_ms)
        && terminal
}

/// Rule — Fence an executing removal at its deadline or later.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_fence_result(phase, now_ms, deadline_ms, result)))]
pub fn removal_fence_expired(phase: OpExecPhase, now_ms: i64, deadline_ms: i64) -> bool {
    matches!(phase, OpExecPhase::Executing) && now_ms >= deadline_ms
}

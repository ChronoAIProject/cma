//! Decide whether an Agent control may hold its parents, and what each parent must still show.
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the rows of one Agent show about its creation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct UndispatchedRows<'a> {
    pub agent_operation: Option<&'a str>,
    pub sandbox_operation: Option<&'a str>,
    pub sandbox: SandboxStatus,
    pub profile_slot: Option<u16>,
    pub profile_matches: bool,
    pub worktree: WorktreeStatus,
    pub never_opened: bool,
}

/// Why a control holds the parents of its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FencePurpose {
    Control,
    Claim,
    Restart,
}

/// What a parent must still show when the control writes into it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParentGuard {
    pub names_status: bool,
    pub needs_active: bool,
}

// Rule — An Agent was never dispatched only when one lifecycle operation created it with its Sandbox, its Workspace came from that Sandbox profile, neither the Sandbox nor the Worktree left its start, and nothing records an open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures undispatched_lineage_rule(rows, result)))]
pub fn undispatched_lineage(rows: UndispatchedRows<'_>) -> bool {
    let created_together = match (rows.agent_operation, rows.sandbox_operation) {
        (Some(agent), Some(sandbox)) => agent == sandbox,
        _ => false,
    };
    created_together
        && matches!(
            rows.sandbox,
            SandboxStatus::Provisioning | SandboxStatus::Active
        )
        && rows.profile_slot.is_some()
        && rows.profile_matches
        && matches!(
            rows.worktree,
            WorktreeStatus::Creating | WorktreeStatus::Failed
        )
        && rows.never_opened
}

// Rule — A Workspace permits a Stop while it is ready or being removed, and during its preparation only the local claim of an Agent that was never dispatched.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_stop_rule(workspace, local_claim, undispatched, result)))]
pub fn stop_permitted(workspace: WorkspaceStatus, local_claim: bool, undispatched: bool) -> bool {
    match workspace {
        WorkspaceStatus::Ready | WorkspaceStatus::Removing => true,
        WorkspaceStatus::Preparing => local_claim && undispatched,
        WorkspaceStatus::Failed | WorkspaceStatus::Removed => false,
    }
}

// Rule — A Stop holds its parents only when the Workspace permits it and only at the status that was read, and a Restart only while no parent is cleaned up or retired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_guard_rule(purpose, stopping, workspace, undispatched, result)))]
pub fn parent_guard(
    purpose: FencePurpose,
    stopping: bool,
    workspace: WorkspaceStatus,
    undispatched: bool,
) -> Option<ParentGuard> {
    let local_claim = matches!(purpose, FencePurpose::Claim);
    if stopping && !stop_permitted(workspace, local_claim, undispatched) {
        return None;
    }
    Some(ParentGuard {
        names_status: stopping,
        needs_active: matches!(purpose, FencePurpose::Restart),
    })
}

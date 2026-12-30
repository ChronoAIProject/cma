//! Terminal receipt and identity rules shared by the Workspace writers.

use crate::fenced_timeout::{rollback_phase, wall_budget_open};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceReceiptKind {
    Ready,
    Discarded,
    Removed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceTerminalPlan {
    pub from: WorkspaceStatus,
    pub terminal: WorkspaceStatus,
    pub operation_name: &'static str,
    pub requires_live_execution: bool,
}

/// Rule — Only the admitted Workspace operation may publish its terminal receipt. Ready needs live execution, discard settles cleanup, and removal may settle in rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_terminal_plan_result(status, kind, phase, receipt, result)))]
pub fn workspace_terminal_plan(
    status: WorkspaceStatus,
    kind: MajorOpKind,
    phase: OpExecPhase,
    receipt: WorkspaceReceiptKind,
) -> Option<WorkspaceTerminalPlan> {
    match (status, kind, receipt) {
        (WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace, WorkspaceReceiptKind::Ready) => {
            Some(WorkspaceTerminalPlan {
                from: status,
                terminal: WorkspaceStatus::Ready,
                operation_name: "create_workspace",
                requires_live_execution: true,
            })
        }
        (
            WorkspaceStatus::Preparing,
            MajorOpKind::CreateWorkspace,
            WorkspaceReceiptKind::Discarded,
        ) => Some(WorkspaceTerminalPlan {
            from: status,
            terminal: WorkspaceStatus::Failed,
            operation_name: "create_workspace",
            requires_live_execution: false,
        }),
        (
            WorkspaceStatus::Removing,
            MajorOpKind::RemoveWorkspace,
            WorkspaceReceiptKind::Removed,
        ) => Some(WorkspaceTerminalPlan {
            from: status,
            terminal: WorkspaceStatus::Removed,
            operation_name: "remove_workspace",
            requires_live_execution: matches!(phase, OpExecPhase::Executing),
        }),
        _ => None,
    }
}

/// Rule — Live publication requires the executing phase strictly before the original execution deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_publication_window_result(phase, now_ms, deadline_ms, result)))]
pub fn workspace_publication_window(phase: OpExecPhase, now_ms: i64, deadline_ms: i64) -> bool {
    matches!(phase, OpExecPhase::Executing) && wall_budget_open(now_ms, deadline_ms)
}

/// Rule — Admit the exact terminal receipt under the stored operation and require live execution when that receipt can still have an unsettled effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_publication_plan_result(status, kind, phase, receipt, now_ms, deadline_ms, result)))]
pub fn workspace_publication_plan(
    status: WorkspaceStatus,
    kind: MajorOpKind,
    phase: OpExecPhase,
    receipt: WorkspaceReceiptKind,
    now_ms: i64,
    deadline_ms: i64,
) -> Option<WorkspaceTerminalPlan> {
    let plan = workspace_terminal_plan(status, kind, phase, receipt)?;
    if plan.requires_live_execution && !workspace_publication_window(phase, now_ms, deadline_ms) {
        return None;
    }
    Some(plan)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspacePublicationIdentity<'a> {
    pub workspace_id: &'a str,
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub revision: u64,
}

/// Rule — A terminal snapshot must refer to the same child, Sandbox, owner, name, path and revision as the claimed Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_publication_identity_result(claimed, observed, result)))]
pub fn same_workspace_publication_identity(
    claimed: WorkspacePublicationIdentity<'_>,
    observed: WorkspacePublicationIdentity<'_>,
) -> bool {
    claimed.workspace_id == observed.workspace_id
        && claimed.sandbox_id == observed.sandbox_id
        && claimed.owner == observed.owner
        && claimed.name == observed.name
        && claimed.path == observed.path
        && claimed.revision == observed.revision
}

/// Rule — The Workspace's Sandbox ID and owner must both match the observed parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_parent_identity_result(sandbox_id, owner, parent_id, parent_owner, result)))]
pub fn workspace_parent_identity_matches(
    sandbox_id: &str,
    owner: &str,
    parent_id: &str,
    parent_owner: &str,
) -> bool {
    sandbox_id == parent_id && owner == parent_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceReadbackLease {
    Numbered,
    DiscardedInitialization,
}

/// Rule — Read back the retained discard lease only for a Failed Workspace receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_readback_lease_result(terminal, result)))]
pub fn workspace_readback_lease(terminal: WorkspaceStatus) -> WorkspaceReadbackLease {
    if matches!(terminal, WorkspaceStatus::Failed) {
        WorkspaceReadbackLease::DiscardedInitialization
    } else {
        WorkspaceReadbackLease::Numbered
    }
}

/// Rule — A Workspace effect requires delivered credentials, an idle checkpoint gate and no outstanding retirement archive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_effect_parent_gate_result(credential_delivered, capturing, archive_pending, result)))]
pub fn workspace_effect_parent_gate(
    credential_delivered: bool,
    capturing: bool,
    archive_pending: bool,
) -> bool {
    credential_delivered && !capturing && !archive_pending
}

/// Scalar Sandbox authority observed before dispatch and under the publication lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceParentReadback<'a> {
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub key_generation: u64,
    pub runtime_generation: u64,
}

/// Rule — The locked parent must carry the same owner, status, credential generation and runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_parent_readback_result(expected, observed, result)))]
pub fn workspace_parent_readback_matches(
    expected: WorkspaceParentReadback<'_>,
    observed: WorkspaceParentReadback<'_>,
) -> bool {
    expected.owner == observed.owner
        && expected.status as u8 == observed.status as u8
        && expected.key_generation == observed.key_generation
        && expected.runtime_generation == observed.runtime_generation
}

/// The retained error from an acknowledged failure or an uncertain commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceCommitFailure<E> {
    Definitive(E),
    Uncertain(E),
}

/// A publication already acknowledged, or the receipt that a majority read must verify.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceCommitPlan<E> {
    Published,
    ReadBack {
        error: E,
        lease: WorkspaceReadbackLease,
    },
}

/// Rule — An acknowledged commit publishes immediately. An uncertain commit requires the exact retained receipt. A definitive failure returns its original error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_commit_plan_result(acknowledgment, status, result)))]
pub fn workspace_commit_plan<E>(
    acknowledgment: Result<(), WorkspaceCommitFailure<E>>,
    status: WorkspaceStatus,
) -> Result<WorkspaceCommitPlan<E>, E> {
    match acknowledgment {
        Ok(()) => Ok(WorkspaceCommitPlan::Published),
        Err(WorkspaceCommitFailure::Uncertain(error)) => Ok(WorkspaceCommitPlan::ReadBack {
            error,
            lease: workspace_readback_lease(status),
        }),
        Err(WorkspaceCommitFailure::Definitive(error)) => Err(error),
    }
}

/// Rule — A Workspace can pin or fence effects only for its current initialization or removal kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_effect_operation_result(status, kind, result)))]
pub fn workspace_effect_operation(
    status: WorkspaceStatus,
    kind: MajorOpKind,
) -> Option<&'static str> {
    match (status, kind) {
        (WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace) => Some("create_workspace"),
        (WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace) => Some("remove_workspace"),
        _ => None,
    }
}

/// Rule — Enter fencing rollback from execution at or after the stored deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_rollback_due_result(phase, now_ms, deadline_ms, result)))]
pub fn workspace_rollback_due(phase: OpExecPhase, now_ms: i64, deadline_ms: i64) -> bool {
    !rollback_phase(phase) && !wall_budget_open(now_ms, deadline_ms)
}

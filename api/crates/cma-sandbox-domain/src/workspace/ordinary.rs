//! Ordinary work eligibility from the retained Workspace.

use crate::{lease::MajorOpKind, status::WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ordinary_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_operation_kind_rule(status, result)))]
pub fn workspace_operation_kind(status: WorkspaceStatus) -> Option<MajorOpKind> {
    match status {
        WorkspaceStatus::Preparing => Some(MajorOpKind::CreateWorkspace),
        WorkspaceStatus::Removing => Some(MajorOpKind::RemoveWorkspace),
        WorkspaceStatus::Ready | WorkspaceStatus::Failed | WorkspaceStatus::Removed => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_pending_operation_rule(status, result)))]
pub fn workspace_pending_operation(status: WorkspaceStatus) -> bool {
    workspace_operation_kind(status).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_work_settled_rule(status, lease, result)))]
pub fn workspace_work_settled<Lease>(status: WorkspaceStatus, lease: Option<&Lease>) -> bool {
    !workspace_pending_operation(status) && lease.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_initial_preparation_rule(status, commit, recovery, result)))]
pub fn workspace_initial_preparation<Recovery>(
    status: WorkspaceStatus,
    commit: Option<&str>,
    recovery: Option<&Recovery>,
) -> bool {
    matches!(status, WorkspaceStatus::Preparing) && commit.is_none() && recovery.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_unclaimed_prepare_rule(
    status, commit, recovery, lease, next_fence, attempts, result
)))]
pub fn workspace_unclaimed_prepare<Recovery, Lease>(
    status: WorkspaceStatus,
    commit: Option<&str>,
    recovery: Option<&Recovery>,
    lease: Option<&Lease>,
    next_fence: u64,
    attempts: u32,
) -> bool {
    workspace_initial_preparation(status, commit, recovery)
        && lease.is_none()
        && next_fence == 1
        && attempts == 0
}

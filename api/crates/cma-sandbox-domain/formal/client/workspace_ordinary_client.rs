use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::WorkspaceStatus;
use cma_sandbox_domain::workspace::{
    workspace_initial_preparation, workspace_operation_kind, workspace_pending_operation,
    workspace_unclaimed_prepare, workspace_work_settled,
};
use vstd::prelude::*;

verus! {

pub fn check_workspace_operation_kind() {
    let prepare = workspace_operation_kind(WorkspaceStatus::Preparing);
    let remove = workspace_operation_kind(WorkspaceStatus::Removing);
    let ready = workspace_operation_kind(WorkspaceStatus::Ready);
    assert(prepare == Some(MajorOpKind::CreateWorkspace) && remove == Some(MajorOpKind::RemoveWorkspace) && ready is None); // checks workspace_operation_kind_rule with workspace_ordinary_client::check_workspace_operation_kind in store_cases::workspace_ordinary_work_uses_retained_status_and_custody
}

pub fn check_workspace_pending_operation() {
    let removing = workspace_pending_operation(WorkspaceStatus::Removing);
    let removed = workspace_pending_operation(WorkspaceStatus::Removed);
    assert(removing && !removed); // checks workspace_pending_operation_rule with workspace_ordinary_client::check_workspace_pending_operation in store_cases::workspace_ordinary_work_uses_retained_status_and_custody
}

pub fn check_workspace_work_settled(lease: &u64) {
    let held = workspace_work_settled(WorkspaceStatus::Ready, Some(lease));
    let vacant = workspace_work_settled::<u64>(WorkspaceStatus::Ready, None);
    assert(!held && vacant); // checks workspace_work_settled_rule with workspace_ordinary_client::check_workspace_work_settled in store_cases::workspace_ordinary_work_uses_retained_status_and_custody
}

pub fn check_workspace_initial_preparation(recovery: &u64) {
    let recovering = workspace_initial_preparation(WorkspaceStatus::Preparing, None, Some(recovery));
    let fresh = workspace_initial_preparation::<u64>(WorkspaceStatus::Preparing, None, None);
    assert(!recovering && fresh); // checks workspace_initial_preparation_rule with workspace_ordinary_client::check_workspace_initial_preparation in store_cases::workspace_ordinary_work_uses_retained_status_and_custody
}

pub fn check_workspace_unclaimed_prepare() {
    let zero = workspace_unclaimed_prepare::<u64, u64>(
        WorkspaceStatus::Preparing, None, None, None, 0, 0,
    );
    let first = workspace_unclaimed_prepare::<u64, u64>(
        WorkspaceStatus::Preparing, None, None, None, 1, 0,
    );
    assert(!zero && first); // checks workspace_unclaimed_prepare_rule with workspace_ordinary_client::check_workspace_unclaimed_prepare in store_cases::workspace_ordinary_work_uses_retained_status_and_custody
}

}

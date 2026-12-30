use cma_operation_runner::workspace::publication::{
    same_workspace_publication_identity, workspace_publication_window, workspace_readback_lease, workspace_terminal_plan,
    WorkspacePublicationIdentity, WorkspaceReceiptKind,
};
use cma_sandbox_domain::lease::OpExecPhase as WorkspacePublicationPhase;

verus! {

pub fn check_workspace_terminal_plan() {
    let discard = workspace_terminal_plan(
        WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace, WorkspacePublicationPhase::FencingRollback,
        WorkspaceReceiptKind::Discarded,
    );
    assert(discard matches Some(plan) && !plan.requires_live_execution); // checks workspace_terminal_plan_result with check_workspace_terminal_plan in workspace_publication::terminal_plan_binds_receipt_to_custody
    assert(discard matches Some(plan) && plan.terminal is Failed && plan.operation_name@ == "create_workspace"@);
    let ready = workspace_terminal_plan(
        WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace, WorkspacePublicationPhase::Executing,
        WorkspaceReceiptKind::Ready,
    );
    assert(ready matches Some(plan) && plan.terminal is Ready && plan.requires_live_execution);
    let refused = workspace_terminal_plan(
        WorkspaceStatus::Preparing, MajorOpKind::RemoveWorkspace, WorkspacePublicationPhase::Executing,
        WorkspaceReceiptKind::Ready,
    );
    assert(refused is None);
    let removed = workspace_terminal_plan(
        WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace, WorkspacePublicationPhase::FencingRollback,
        WorkspaceReceiptKind::Removed,
    );
    assert(removed matches Some(plan) && plan.terminal is Removed && !plan.requires_live_execution);
}

pub fn check_workspace_publication_window() {
    let live = workspace_publication_window(WorkspacePublicationPhase::Executing, 6, 7);
    assert(live); // checks workspace_publication_window_result with check_workspace_publication_window in workspace_publication::publication_window_requires_executing_and_strict_time
    let equality = workspace_publication_window(WorkspacePublicationPhase::Executing, 7, 7);
    assert(!equality);
    let fenced = workspace_publication_window(WorkspacePublicationPhase::FencingRollback, 6, 7);
    assert(!fenced);
}

pub fn check_workspace_publication_identity() {
    let claimed = WorkspacePublicationIdentity {
        workspace_id: "workspace", sandbox_id: "parent", owner: "owner",
        name: "name", path: "/home/cma/name", revision: 7,
    };
    let changed = WorkspacePublicationIdentity { revision: 8, ..claimed };
    let refused = same_workspace_publication_identity(claimed, changed);
    assert(!refused); // checks workspace_publication_identity_result with check_workspace_publication_identity in workspace_publication::publication_identity_checks_every_field
    let accepted = same_workspace_publication_identity(claimed, claimed);
    assert(accepted);
}

pub fn check_workspace_readback_lease() {
    let failed = workspace_readback_lease(WorkspaceStatus::Failed);
    assert(failed is DiscardedInitialization); // checks workspace_readback_lease_result with check_workspace_readback_lease in workspace_publication::unknown_commit_selects_the_retained_receipt_lease
    let initialized = workspace_readback_lease(WorkspaceStatus::Ready);
    assert(initialized is Numbered);
    let removed = workspace_readback_lease(WorkspaceStatus::Removed);
    assert(removed is Numbered);
}

}

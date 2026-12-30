use cma_operation_runner::workspace::publication::{
    same_workspace_publication_identity, workspace_publication_window, workspace_readback_lease, workspace_terminal_plan,
    workspace_commit_plan, workspace_effect_operation, workspace_parent_identity_matches,
    workspace_publication_plan, workspace_rollback_due, WorkspaceCommitFailure,
    workspace_effect_parent_gate, workspace_parent_readback_matches, WorkspaceCommitPlan,
    WorkspaceParentReadback, WorkspacePublicationIdentity, WorkspaceReceiptKind,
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


pub fn check_workspace_parent_identity() {
    let wrong_owner = workspace_parent_identity_matches("parent", "owner", "parent", "peer");
    assert(!wrong_owner); // checks workspace_parent_identity_result with check_workspace_parent_identity in workspace_publication::parent_identity_requires_both_sandbox_and_owner
    let wrong_parent = workspace_parent_identity_matches("parent", "owner", "other", "owner");
    assert(!wrong_parent);
    let same = workspace_parent_identity_matches("parent", "owner", "parent", "owner");
    assert(same);
}

pub fn check_workspace_commit_plan() {
    let unknown = workspace_commit_plan(
        Err(WorkspaceCommitFailure::Uncertain(31u8)), WorkspaceStatus::Failed,
    );
    assert(unknown matches Ok(WorkspaceCommitPlan::ReadBack { error, lease })
        && error == 31 && lease is DiscardedInitialization); // checks workspace_commit_plan_result with check_workspace_commit_plan in workspace_publication::commit_plan_preserves_the_error_and_reconciles_only_uncertainty
    let ready = workspace_commit_plan(
        Err(WorkspaceCommitFailure::Uncertain(17u8)), WorkspaceStatus::Ready,
    );
    assert(ready matches Ok(WorkspaceCommitPlan::ReadBack { lease, .. }) && lease is Numbered);
    let acknowledged = workspace_commit_plan::<u8>(Ok(()), WorkspaceStatus::Ready);
    assert(acknowledged == Ok(WorkspaceCommitPlan::Published));
    let refused = workspace_commit_plan(
        Err(WorkspaceCommitFailure::Definitive(15u8)), WorkspaceStatus::Ready,
    );
    assert(refused == Err(15u8));
}


pub fn check_workspace_effect_operation() {
    let create = workspace_effect_operation(WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace);
    assert(create matches Some(name) && name@ == "create_workspace"@); // checks workspace_effect_operation_result with check_workspace_effect_operation in workspace_publication::effect_operation_requires_the_exact_status_and_kind
    let remove = workspace_effect_operation(WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace);
    assert(remove matches Some(name) && name@ == "remove_workspace"@);
    let refused = workspace_effect_operation(WorkspaceStatus::Removing, MajorOpKind::CreateWorkspace);
    assert(refused is None);
}

pub fn check_workspace_rollback_due() {
    let equality = workspace_rollback_due(WorkspacePublicationPhase::Executing, 7, 7);
    assert(equality); // checks workspace_rollback_due_result with check_workspace_rollback_due in workspace_publication::rollback_starts_at_the_deadline_only_from_execution
    let early = workspace_rollback_due(WorkspacePublicationPhase::Executing, 6, 7);
    assert(!early);
    let repeating = workspace_rollback_due(WorkspacePublicationPhase::FencingRollback, 8, 7);
    assert(!repeating);
}


pub fn check_workspace_publication_plan() {
    let expired = workspace_publication_plan(
        WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace,
        WorkspacePublicationPhase::Executing, WorkspaceReceiptKind::Ready, 7, 7,
    );
    assert(expired is None); // checks workspace_publication_plan_result with check_workspace_publication_plan in workspace_publication::terminal_publication_distinguishes_live_effect_and_confirmed_cleanup
    let live = workspace_publication_plan(
        WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace,
        WorkspacePublicationPhase::Executing, WorkspaceReceiptKind::Ready, 6, 7,
    );
    assert(live matches Some(plan) && plan.terminal is Ready);
    let discard = workspace_publication_plan(
        WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace,
        WorkspacePublicationPhase::FencingRollback, WorkspaceReceiptKind::Discarded, 8, 7,
    );
    assert(discard matches Some(plan) && plan.terminal is Failed);
    let removed = workspace_publication_plan(
        WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace,
        WorkspacePublicationPhase::FencingRollback, WorkspaceReceiptKind::Removed, 8, 7,
    );
    assert(removed matches Some(plan) && plan.terminal is Removed);
}


pub fn check_workspace_effect_parent_gate() {
    let archive = workspace_effect_parent_gate(true, false, true);
    assert(!archive); // checks workspace_effect_parent_gate_result with check_workspace_effect_parent_gate in workspace_publication::parent_effect_requires_delivered_credentials_and_no_pending_gate
    let admitted = workspace_effect_parent_gate(true, false, false);
    assert(admitted);
    let capturing = workspace_effect_parent_gate(true, true, false);
    assert(!capturing);
    let undelivered = workspace_effect_parent_gate(false, false, false);
    assert(!undelivered);
}

pub fn check_workspace_parent_readback() {
    let expected = WorkspaceParentReadback {
        owner: "owner", status: SandboxStatus::Active, key_generation: 3, runtime_generation: 7,
    };
    let runtime_changed = WorkspaceParentReadback { runtime_generation: 8, ..expected };
    let refuses_runtime_change = workspace_parent_readback_matches(expected, runtime_changed);
    assert(!refuses_runtime_change); // checks workspace_parent_readback_result with check_workspace_parent_readback in workspace_publication::parent_readback_rejects_any_authority_change
    let credential_changed = WorkspaceParentReadback { key_generation: 4, ..expected };
    let refuses_credential_change = workspace_parent_readback_matches(expected, credential_changed);
    assert(!refuses_credential_change);
    let unchanged = workspace_parent_readback_matches(expected, expected);
    assert(unchanged);
}

}

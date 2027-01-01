use cma_core_store::agent_control_lineage::fence::rules::*;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use vstd::prelude::*;

verus! {

fn a_new_lineage_was_never_dispatched() {
    proof { reveal_strlit("create"); reveal_strlit("other"); }
    let rows = UndispatchedRows { agent_operation: Some("create"), sandbox_operation: Some("create"), sandbox: SandboxStatus::Provisioning, profile_slot: Some(1), profile_matches: true, worktree: WorktreeStatus::Creating, never_opened: true };
    let fresh = undispatched_lineage(rows);
    let failed = undispatched_lineage(UndispatchedRows { sandbox: SandboxStatus::Active, worktree: WorktreeStatus::Failed, ..rows });
    let foreign = undispatched_lineage(UndispatchedRows { sandbox_operation: Some("other"), ..rows });
    let manual = undispatched_lineage(UndispatchedRows { agent_operation: None, sandbox_operation: None, ..rows });
    let paused = undispatched_lineage(UndispatchedRows { sandbox: SandboxStatus::Paused, ..rows });
    let added = undispatched_lineage(UndispatchedRows { profile_slot: None, ..rows });
    let changed = undispatched_lineage(UndispatchedRows { profile_matches: false, ..rows });
    let ready = undispatched_lineage(UndispatchedRows { worktree: WorktreeStatus::Ready, ..rows });
    let opened = undispatched_lineage(UndispatchedRows { never_opened: false, ..rows });
    assert(fresh && failed && !foreign && !manual && !paused && !added && !changed && !ready && !opened); // checks undispatched_lineage_rule with control_lineage_fence_client::a_new_lineage_was_never_dispatched in control_parents::only_a_new_lineage_of_one_operation_was_never_dispatched
}

fn a_workspace_permits_a_stop_by_its_status() {
    let ready = stop_permitted(WorkspaceStatus::Ready, false, false);
    let removing = stop_permitted(WorkspaceStatus::Removing, false, false);
    let local = stop_permitted(WorkspaceStatus::Preparing, true, true);
    let foreign = stop_permitted(WorkspaceStatus::Preparing, false, true);
    let opened = stop_permitted(WorkspaceStatus::Preparing, true, false);
    let failed = stop_permitted(WorkspaceStatus::Failed, true, true);
    let removed = stop_permitted(WorkspaceStatus::Removed, true, true);
    assert(ready && removing && local && !foreign && !opened && !failed && !removed); // checks lineage_stop_rule with control_lineage_fence_client::a_workspace_permits_a_stop_by_its_status in control_parents::a_workspace_permits_a_stop_by_its_status
}

fn each_purpose_names_its_guard() {
    let stop = parent_guard(FencePurpose::Control, true, WorkspaceStatus::Ready, false);
    let other = parent_guard(FencePurpose::Control, false, WorkspaceStatus::Failed, false);
    let restart = parent_guard(FencePurpose::Restart, false, WorkspaceStatus::Ready, false);
    let claim = parent_guard(FencePurpose::Claim, true, WorkspaceStatus::Preparing, true);
    let late = parent_guard(FencePurpose::Control, true, WorkspaceStatus::Preparing, true);
    assert(stop == Some(ParentGuard { names_status: true, needs_active: false }) && other == Some(ParentGuard { names_status: false, needs_active: false }) && restart == Some(ParentGuard { names_status: false, needs_active: true }) && claim == Some(ParentGuard { names_status: true, needs_active: false }) && late is None); // checks lineage_guard_rule with control_lineage_fence_client::each_purpose_names_its_guard in control_parents::each_purpose_names_what_its_parents_must_show
}

} // verus!

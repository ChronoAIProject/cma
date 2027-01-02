use cma_core_store::operation_rules::control_lineage_rules::{
    control_effect_fields, control_lineage_step, control_stop_workspace, ControlLineage, ControlLineageProgress,
    ControlLineageStep, LineageParent, LineageParentFilter, StopWorkspacePermit,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn check_control_effect_fields() {
    let fields = control_effect_fields();
    assert(fields@[0]@ == "startup_open_payload"@ && fields@[1]@ == "startup_open_provenance"@ && fields@[2]@ == "startup_ready_receipt"@ && fields@[3]@ == "startup_purge_reservation"@ && fields@[4]@ == "startup_failure_receipt"@ && fields@[5]@ == "owner_stop_acknowledgement"@); // checks control_effect_fields_result with control_lineage_rules_client::check_control_effect_fields in control_lineage_rules::keeps_the_original_effect_witness_fields
}

pub fn check_control_lineage_step() {
    proof { reveal_strlit("control"); }
    let parents = ControlLineage {
        operation: "control", incumbent: Some((MajorOpKind::StopAgent, "control")),
        agent: "agent", owner: "owner", agent_workspace: "workspace", agent_sandbox: "sandbox",
        worktree: LineageParent { id: "tree", revision: 7 },
        workspace: LineageParent { id: "workspace", revision: 8 },
        sandbox: LineageParent { id: "sandbox", revision: 9 },
        workspace_status: WorkspaceStatus::Preparing, local_claim: true,
        excludes_parent_cleanup: false,
    };
    let mut progress = ControlLineageProgress {
        undispatched: None, worktree_matches: None, workspace_matches: None, sandbox_matches: None,
    };
    let check = control_lineage_step(&parents, &progress);
    progress.undispatched = Some(true);
    let tree = control_lineage_step(&parents, &progress);
    progress.worktree_matches = Some(1);
    let workspace = control_lineage_step(&parents, &progress);
    progress.workspace_matches = Some(0);
    let refusal = control_lineage_step(&parents, &progress);
    progress.workspace_matches = Some(1);
    let sandbox = control_lineage_step(&parents, &progress);
    assert(check is CheckUndispatched && (tree matches ControlLineageStep::Mark { filter: LineageParentFilter::Worktree { id, .. }, revision: 7, advance_sequence: 1, .. } && id@ == "tree"@) && (workspace matches ControlLineageStep::Mark { filter: LineageParentFilter::Workspace { status: Some(WorkspaceStatus::Preparing), .. }, revision: 8, .. }) && refusal is Conflict && (sandbox matches ControlLineageStep::Mark { filter: LineageParentFilter::Sandbox { .. }, revision: 9, .. })); // checks control_lineage_step_result with control_lineage_rules_client::check_control_lineage_step in control_lineage_rules::checks_permission_and_marks_the_three_exact_parents_in_order
}

pub fn check_control_stop_workspace() {
    let ready = control_stop_workspace(WorkspaceStatus::Ready, false, None);
    let removing = control_stop_workspace(WorkspaceStatus::Removing, false, Some(false));
    let preparing = control_stop_workspace(WorkspaceStatus::Preparing, true, None);
    let refused = control_stop_workspace(WorkspaceStatus::Preparing, false, Some(true));
    assert(ready is Allowed && removing is Allowed && preparing is CheckUndispatched && refused is Refused); // checks control_stop_workspace_result with control_lineage_rules_client::check_control_stop_workspace in control_lineage_rules::only_local_preparing_stop_asks_for_an_undispatched_witness
}

}

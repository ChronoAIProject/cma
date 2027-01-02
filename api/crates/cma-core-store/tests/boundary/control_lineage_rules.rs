use cma_core_store::operation_rules::control_lineage_rules::{
    control_effect_fields, control_lineage_step, ControlLineage, ControlLineageProgress,
    ControlLineageStep, LineageParent, LineageParentFilter,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::WorkspaceStatus};

#[test]
fn keeps_the_original_effect_witness_fields() {
    assert_eq!(
        control_effect_fields(),
        [
            "startup_open_payload",
            "startup_open_provenance",
            "startup_ready_receipt",
            "startup_purge_reservation",
            "startup_failure_receipt",
            "owner_stop_acknowledgement",
        ],
    );
}

#[test]
fn checks_permission_and_marks_the_three_exact_parents_in_order() {
    use ControlLineageStep::{CheckStopWorkspace, Conflict, Fenced, Mark};
    let mut input = ControlLineage {
        operation: "control",
        incumbent: Some((MajorOpKind::StopAgent, "control")),
        agent: "agent",
        owner: "owner",
        agent_workspace: "agent-workspace",
        agent_sandbox: "agent-sandbox",
        worktree: LineageParent {
            id: "tree",
            revision: 7,
        },
        workspace: LineageParent {
            id: "workspace",
            revision: 8,
        },
        sandbox: LineageParent {
            id: "sandbox",
            revision: 9,
        },
        workspace_status: WorkspaceStatus::Preparing,
        local_claim: true,
        excludes_parent_cleanup: false,
    };
    let mut progress = ControlLineageProgress::default();

    assert_eq!(
        control_lineage_step(&input, &progress),
        CheckStopWorkspace { local_claim: true }
    );
    progress.stop_permitted = Some(false);
    assert_eq!(control_lineage_step(&input, &progress), Conflict);
    progress.stop_permitted = Some(true);
    assert_eq!(
        control_lineage_step(&input, &progress),
        Mark {
            filter: LineageParentFilter::Worktree {
                id: "tree",
                workspace: "agent-workspace",
                sandbox: "agent-sandbox",
                agent: "agent",
            },
            owner: "owner",
            revision: 7,
            operation: "control",
            advance_sequence: 1,
        },
    );
    progress.worktree_matches = Some(2);
    assert_eq!(control_lineage_step(&input, &progress), Conflict);
    progress.worktree_matches = Some(1);
    assert_eq!(
        control_lineage_step(&input, &progress),
        Mark {
            filter: LineageParentFilter::Workspace {
                id: "workspace",
                sandbox: "agent-sandbox",
                status: Some(WorkspaceStatus::Preparing),
                exclude_cleanup: false,
            },
            owner: "owner",
            revision: 8,
            operation: "control",
            advance_sequence: 1,
        },
    );
    progress.workspace_matches = Some(0);
    assert_eq!(control_lineage_step(&input, &progress), Conflict);
    progress.workspace_matches = Some(1);
    assert_eq!(
        control_lineage_step(&input, &progress),
        Mark {
            filter: LineageParentFilter::Sandbox {
                id: "sandbox",
                exclude_cleanup: false
            },
            owner: "owner",
            revision: 9,
            operation: "control",
            advance_sequence: 1,
        },
    );
    progress.sandbox_matches = Some(0);
    assert_eq!(control_lineage_step(&input, &progress), Conflict);
    progress.sandbox_matches = Some(1);
    assert_eq!(control_lineage_step(&input, &progress), Fenced);

    input.incumbent = Some((MajorOpKind::DeleteAgent, "control"));
    input.excludes_parent_cleanup = true;
    assert!(matches!(
        control_lineage_step(&input, &ControlLineageProgress::default()),
        Mark {
            filter: LineageParentFilter::Worktree { .. },
            ..
        }
    ));
    input.workspace.revision = i64::MAX as u64 + 1;
    assert_eq!(control_lineage_step(&input, &progress), Conflict);
}

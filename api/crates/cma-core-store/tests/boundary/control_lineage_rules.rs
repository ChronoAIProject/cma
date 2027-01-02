use cma_core_store::operation_rules::control_lineage_rules::{
    control_effect_fields, control_lineage_step, control_stop_workspace, ControlLineage,
    ControlLineageProgress, ControlLineageStep, LineageParent, LineageParentFilter,
    StopWorkspacePermit,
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
    use ControlLineageStep::{CheckUndispatched, Conflict, Fenced, Mark};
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

    assert_eq!(control_lineage_step(&input, &progress), CheckUndispatched);
    progress.undispatched = Some(false);
    assert_eq!(control_lineage_step(&input, &progress), Conflict);
    progress.undispatched = Some(true);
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

    input.incumbent = Some((MajorOpKind::StopAgent, "other-control"));
    let first = ControlLineageProgress::default();
    assert!(matches!(
        control_lineage_step(&input, &first),
        Mark {
            filter: LineageParentFilter::Worktree { .. },
            ..
        }
    ));
    input.incumbent = Some((MajorOpKind::RestartAgent, "control"));
    input.excludes_parent_cleanup = true;
    let worktree_marked = ControlLineageProgress {
        worktree_matches: Some(1),
        ..first
    };
    assert!(matches!(
        control_lineage_step(&input, &worktree_marked),
        Mark {
            filter: LineageParentFilter::Workspace {
                status: None,
                exclude_cleanup: true,
                ..
            },
            ..
        }
    ));
    let workspace_marked = ControlLineageProgress {
        workspace_matches: Some(1),
        ..worktree_marked
    };
    assert!(matches!(
        control_lineage_step(&input, &workspace_marked),
        Mark {
            filter: LineageParentFilter::Sandbox {
                exclude_cleanup: true,
                ..
            },
            ..
        }
    ));
    let fenced = ControlLineageProgress {
        sandbox_matches: Some(1),
        ..workspace_marked
    };
    assert_eq!(control_lineage_step(&input, &fenced), Fenced);
    input.workspace.revision = i64::MAX as u64 + 1;
    assert_eq!(control_lineage_step(&input, &progress), Conflict);
}

#[test]
fn only_local_preparing_stop_asks_for_an_undispatched_witness() {
    use StopWorkspacePermit::{Allowed, CheckUndispatched, Refused};
    use WorkspaceStatus::{Failed, Preparing, Ready, Removing};

    assert_eq!(control_stop_workspace(Ready, false, None), Allowed);
    assert_eq!(
        control_stop_workspace(Removing, false, Some(false)),
        Allowed
    );
    assert_eq!(
        control_stop_workspace(Preparing, true, None),
        CheckUndispatched
    );
    assert_eq!(control_stop_workspace(Preparing, true, Some(true)), Allowed);
    assert_eq!(
        control_stop_workspace(Preparing, true, Some(false)),
        Refused
    );
    assert_eq!(
        control_stop_workspace(Preparing, false, Some(true)),
        Refused
    );
    assert_eq!(control_stop_workspace(Failed, true, Some(true)), Refused);
}

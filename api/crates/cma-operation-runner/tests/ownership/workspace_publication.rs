use cma_operation_runner::workspace::publication::{
    same_workspace_publication_identity, workspace_publication_window, workspace_terminal_plan,
    WorkspacePublicationIdentity, WorkspaceReceiptKind, WorkspaceTerminalPlan,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::WorkspaceStatus,
};

#[test]
fn terminal_plan_binds_receipt_to_custody() {
    use MajorOpKind::{CreateWorkspace, RemoveWorkspace};
    use OpExecPhase::{Executing, FencingRollback};
    use WorkspaceReceiptKind::{Discarded, Ready, Removed};
    use WorkspaceStatus::{Failed, Preparing, Removing};

    assert_eq!(
        workspace_terminal_plan(Preparing, CreateWorkspace, Executing, Ready),
        Some(WorkspaceTerminalPlan {
            from: Preparing,
            terminal: WorkspaceStatus::Ready,
            operation_name: "create_workspace",
            requires_live_execution: true,
        }),
    );
    assert_eq!(
        workspace_terminal_plan(Preparing, CreateWorkspace, FencingRollback, Discarded),
        Some(WorkspaceTerminalPlan {
            from: Preparing,
            terminal: Failed,
            operation_name: "create_workspace",
            requires_live_execution: false,
        }),
    );
    for (phase, requires_live_execution) in [(Executing, true), (FencingRollback, false)] {
        assert_eq!(
            workspace_terminal_plan(Removing, RemoveWorkspace, phase, Removed),
            Some(WorkspaceTerminalPlan {
                from: Removing,
                terminal: WorkspaceStatus::Removed,
                operation_name: "remove_workspace",
                requires_live_execution,
            }),
        );
    }
    assert_eq!(
        workspace_terminal_plan(Preparing, RemoveWorkspace, Executing, Ready),
        None
    );
    assert_eq!(
        workspace_terminal_plan(Preparing, CreateWorkspace, Executing, Removed),
        None
    );
    assert_eq!(
        workspace_terminal_plan(Removing, CreateWorkspace, FencingRollback, Discarded),
        None
    );
    assert_eq!(
        workspace_terminal_plan(Failed, CreateWorkspace, Executing, Ready),
        None
    );
}

#[test]
fn publication_window_requires_executing_and_strict_time() {
    assert!(workspace_publication_window(OpExecPhase::Executing, 6, 7));
    assert!(!workspace_publication_window(OpExecPhase::Executing, 7, 7));
    assert!(!workspace_publication_window(
        OpExecPhase::FencingRollback,
        6,
        7
    ));
    assert!(workspace_publication_window(
        OpExecPhase::Executing,
        i64::MIN,
        i64::MAX
    ));
}

#[test]
fn publication_identity_checks_every_field() {
    let claimed = WorkspacePublicationIdentity {
        workspace_id: "workspace",
        sandbox_id: "parent",
        owner: "owner",
        name: "name",
        path: "/home/cma/name",
        revision: 7,
    };
    assert!(same_workspace_publication_identity(claimed, claimed));
    for changed in [
        WorkspacePublicationIdentity {
            workspace_id: "other",
            ..claimed
        },
        WorkspacePublicationIdentity {
            sandbox_id: "other",
            ..claimed
        },
        WorkspacePublicationIdentity {
            owner: "other",
            ..claimed
        },
        WorkspacePublicationIdentity {
            name: "other",
            ..claimed
        },
        WorkspacePublicationIdentity {
            path: "/home/cma/other",
            ..claimed
        },
        WorkspacePublicationIdentity {
            revision: 8,
            ..claimed
        },
    ] {
        assert!(!same_workspace_publication_identity(claimed, changed));
    }
}

#[test]
fn unknown_commit_selects_the_retained_receipt_lease() {
    use cma_operation_runner::workspace::publication::{
        workspace_readback_lease,
        WorkspaceReadbackLease::{DiscardedInitialization, Numbered},
    };
    assert_eq!(
        workspace_readback_lease(WorkspaceStatus::Failed),
        DiscardedInitialization
    );
    for status in [
        WorkspaceStatus::Ready,
        WorkspaceStatus::Removed,
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Removing,
    ] {
        assert_eq!(workspace_readback_lease(status), Numbered);
    }
}

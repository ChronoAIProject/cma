use cma_operation_runner::workspace::publication::{
    same_workspace_publication_identity, workspace_commit_plan, workspace_effect_operation,
    workspace_effect_parent_gate, workspace_parent_identity_matches,
    workspace_parent_readback_matches, workspace_publication_plan, workspace_publication_window,
    workspace_rollback_due, workspace_terminal_plan, WorkspaceCommitFailure, WorkspaceCommitPlan,
    WorkspaceParentReadback, WorkspacePublicationIdentity, WorkspaceReadbackLease,
    WorkspaceReceiptKind, WorkspaceTerminalPlan,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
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

#[test]
fn parent_identity_requires_both_sandbox_and_owner() {
    assert!(workspace_parent_identity_matches(
        "sandbox", "owner", "sandbox", "owner"
    ));
    assert!(!workspace_parent_identity_matches(
        "sandbox", "owner", "other", "owner"
    ));
    assert!(!workspace_parent_identity_matches(
        "sandbox", "owner", "sandbox", "other"
    ));
}

#[test]
fn commit_plan_preserves_the_error_and_reconciles_only_uncertainty() {
    for (status, receipt) in [
        (WorkspaceStatus::Ready, WorkspaceReadbackLease::Numbered),
        (
            WorkspaceStatus::Failed,
            WorkspaceReadbackLease::DiscardedInitialization,
        ),
        (WorkspaceStatus::Removed, WorkspaceReadbackLease::Numbered),
    ] {
        assert_eq!(
            workspace_commit_plan::<u8>(Ok(()), status),
            Ok(WorkspaceCommitPlan::Published)
        );
        assert_eq!(
            workspace_commit_plan(Err(WorkspaceCommitFailure::Uncertain(31)), status),
            Ok(WorkspaceCommitPlan::ReadBack {
                error: 31,
                lease: receipt
            }),
        );
        assert_eq!(
            workspace_commit_plan(Err(WorkspaceCommitFailure::Definitive(15)), status),
            Err(15),
        );
    }
}

#[test]
fn effect_operation_requires_the_exact_status_and_kind() {
    use MajorOpKind::{CreateWorkspace, RemoveWorkspace, StartAgent};
    use WorkspaceStatus::{Failed, Preparing, Ready, Removed, Removing};

    assert_eq!(
        workspace_effect_operation(Preparing, CreateWorkspace),
        Some("create_workspace")
    );
    assert_eq!(
        workspace_effect_operation(Removing, RemoveWorkspace),
        Some("remove_workspace")
    );
    for (status, kind) in [
        (Preparing, RemoveWorkspace),
        (Removing, CreateWorkspace),
        (Preparing, StartAgent),
        (Ready, CreateWorkspace),
        (Failed, CreateWorkspace),
        (Removed, RemoveWorkspace),
    ] {
        assert_eq!(workspace_effect_operation(status, kind), None);
    }
}

#[test]
fn rollback_starts_at_the_deadline_only_from_execution() {
    use OpExecPhase::{Executing, FencingRollback};

    assert!(!workspace_rollback_due(Executing, 6, 7));
    assert!(workspace_rollback_due(Executing, 7, 7));
    assert!(workspace_rollback_due(Executing, 8, 7));
    assert!(!workspace_rollback_due(FencingRollback, 8, 7));
    assert!(workspace_rollback_due(Executing, i64::MAX, i64::MIN));
}

#[test]
fn terminal_publication_distinguishes_live_effect_and_confirmed_cleanup() {
    use MajorOpKind::{CreateWorkspace, RemoveWorkspace};
    use OpExecPhase::{Executing, FencingRollback};
    use WorkspaceReceiptKind::{Discarded, Ready, Removed};
    use WorkspaceStatus::{Failed, Preparing, Removing};

    let ready = workspace_publication_plan(Preparing, CreateWorkspace, Executing, Ready, 6, 7);
    assert_eq!(ready.unwrap().terminal, WorkspaceStatus::Ready);
    assert_eq!(
        workspace_publication_plan(Preparing, CreateWorkspace, Executing, Ready, 7, 7),
        None
    );
    assert_eq!(
        workspace_publication_plan(Preparing, CreateWorkspace, FencingRollback, Ready, 6, 7),
        None
    );
    let discarded =
        workspace_publication_plan(Preparing, CreateWorkspace, FencingRollback, Discarded, 8, 7);
    assert_eq!(discarded.unwrap().terminal, Failed);
    assert_eq!(
        workspace_publication_plan(Removing, RemoveWorkspace, Executing, Removed, 7, 7),
        None
    );
    let removed =
        workspace_publication_plan(Removing, RemoveWorkspace, FencingRollback, Removed, 8, 7);
    assert_eq!(removed.unwrap().terminal, WorkspaceStatus::Removed);
}

#[test]
fn parent_effect_requires_delivered_credentials_and_no_pending_gate() {
    assert!(workspace_effect_parent_gate(true, false, false));
    assert!(!workspace_effect_parent_gate(false, false, false));
    assert!(!workspace_effect_parent_gate(true, true, false));
    assert!(!workspace_effect_parent_gate(true, false, true));
}

#[test]
fn parent_readback_rejects_any_authority_change() {
    let expected = WorkspaceParentReadback {
        owner: "owner",
        status: SandboxStatus::Active,
        key_generation: 3,
        runtime_generation: 7,
    };
    assert!(workspace_parent_readback_matches(expected, expected));
    for changed in [
        WorkspaceParentReadback {
            owner: "other",
            ..expected
        },
        WorkspaceParentReadback {
            status: SandboxStatus::Pausing,
            ..expected
        },
        WorkspaceParentReadback {
            key_generation: 4,
            ..expected
        },
        WorkspaceParentReadback {
            runtime_generation: 8,
            ..expected
        },
    ] {
        assert!(!workspace_parent_readback_matches(expected, changed));
    }
}

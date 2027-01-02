use cma_operation_runner::fenced_timeout::create_workspace_publication::*;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::WorkspaceStatus,
};

const FIELDS: WorkspacePublicationFields<'static> = WorkspacePublicationFields {
    id: "workspace",
    sandbox: "sandbox",
    owner: "owner",
    name: "project",
    path: "path",
    revision: 7,
};

fn lease() -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "workspace:sample:create".into(),
        MajorOpKind::CreateWorkspace,
        "member".into(),
        1000,
    )
    .unwrap()
}

#[test]
fn ready_deadline_and_discard_keep_distinct_authority() {
    use CreateWorkspacePublication::*;
    let mut lease = lease();
    let deadline = lease.deadline_at_ms;
    let plan = |lease: &ActiveOpLease, now, parent, owner, effect| {
        create_workspace_publication(
            WorkspaceStatus::Preparing,
            lease,
            now,
            FIELDS,
            parent,
            owner,
            effect,
        )
    };
    assert_eq!(
        plan(
            &lease,
            deadline - 1,
            "sandbox",
            "owner",
            CreateWorkspaceEffect::Ready(FIELDS)
        ),
        Ready
    );
    assert_eq!(
        plan(
            &lease,
            deadline,
            "sandbox",
            "owner",
            CreateWorkspaceEffect::Ready(FIELDS)
        ),
        Conflict
    );
    assert_eq!(
        plan(
            &lease,
            deadline,
            "sandbox",
            "owner",
            CreateWorkspaceEffect::Discard
        ),
        Discard
    );
    for wrong in [
        WorkspacePublicationFields {
            id: "other",
            ..FIELDS
        },
        WorkspacePublicationFields {
            sandbox: "other",
            ..FIELDS
        },
        WorkspacePublicationFields {
            owner: "other",
            ..FIELDS
        },
        WorkspacePublicationFields {
            name: "other",
            ..FIELDS
        },
        WorkspacePublicationFields {
            path: "other",
            ..FIELDS
        },
        WorkspacePublicationFields {
            revision: 8,
            ..FIELDS
        },
    ] {
        assert_eq!(
            plan(
                &lease,
                deadline - 1,
                "sandbox",
                "owner",
                CreateWorkspaceEffect::Ready(wrong)
            ),
            Conflict
        );
    }
    assert_eq!(
        plan(
            &lease,
            deadline,
            "other",
            "owner",
            CreateWorkspaceEffect::Discard
        ),
        Conflict
    );
    assert_eq!(
        plan(
            &lease,
            deadline,
            "sandbox",
            "other",
            CreateWorkspaceEffect::Discard
        ),
        Conflict
    );
    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        plan(
            &lease,
            deadline - 1,
            "sandbox",
            "owner",
            CreateWorkspaceEffect::Ready(FIELDS)
        ),
        Conflict
    );
    assert_eq!(
        plan(
            &lease,
            deadline + 1,
            "sandbox",
            "owner",
            CreateWorkspaceEffect::Discard
        ),
        Discard
    );
    lease.op_kind = MajorOpKind::RemoveWorkspace;
    assert_eq!(
        plan(
            &lease,
            deadline,
            "sandbox",
            "owner",
            CreateWorkspaceEffect::Discard
        ),
        Conflict
    );
}

#[test]
fn terminal_selection_binds_failure_and_write_frame() {
    let ready = WorkspaceTerminalSelection::<u64>::Ready;
    let failed = WorkspaceTerminalSelection::Failed(8u64);
    let removed = WorkspaceTerminalSelection::<u64>::Removed;
    let ready = workspace_terminal_fields(&ready, OpExecPhase::Executing);
    let failed = workspace_terminal_fields(&failed, OpExecPhase::FencingRollback);
    let removing = workspace_terminal_fields(&removed, OpExecPhase::Executing);
    let rollback = workspace_terminal_fields(&removed, OpExecPhase::FencingRollback);
    assert_eq!(
        (
            ready.status,
            ready.failure,
            ready.requires_live_execution,
            ready.retain_discarded_lease,
            ready.settle_creation_recovery
        ),
        (WorkspaceStatus::Ready, None, true, false, true)
    );
    assert_eq!(
        (
            failed.status,
            failed.failure,
            failed.requires_live_execution,
            failed.retain_discarded_lease,
            failed.settle_creation_recovery
        ),
        (WorkspaceStatus::Failed, Some(&8), false, true, true)
    );
    assert_eq!(
        (
            removing.status,
            removing.failure,
            removing.requires_live_execution,
            removing.retain_discarded_lease,
            removing.settle_creation_recovery
        ),
        (WorkspaceStatus::Removed, None, true, false, false)
    );
    assert!(!rollback.requires_live_execution);
}

#[test]
fn terminal_event_preserves_one_exact_payload() {
    assert!(matches!(
        workspace_terminal_event::<u64, u64>(WorkspaceTerminalSelection::Ready, Some(9)),
        WorkspaceTerminalEvent::Ready(9)
    ));
    assert!(matches!(
        workspace_terminal_event::<u64, u64>(WorkspaceTerminalSelection::Ready, None),
        WorkspaceTerminalEvent::MissingCommit
    ));
    assert!(matches!(
        workspace_terminal_event(WorkspaceTerminalSelection::Failed(8), Some(9)),
        WorkspaceTerminalEvent::Failed(8)
    ));
    assert!(matches!(
        workspace_terminal_event::<u64, u64>(WorkspaceTerminalSelection::Removed, None),
        WorkspaceTerminalEvent::Removed
    ));
}

#[test]
fn unknown_commit_reads_exact_terminal_lease_witness() {
    let lease = lease();
    for (status, expected_field) in [
        (WorkspaceStatus::Ready, WorkspaceReceiptLeaseField::Numbered),
        (
            WorkspaceStatus::Failed,
            WorkspaceReceiptLeaseField::Discarded,
        ),
        (
            WorkspaceStatus::Removed,
            WorkspaceReceiptLeaseField::Numbered,
        ),
    ] {
        let WorkspaceCommitAction::ReadBack(key, error) = workspace_commit_action(
            "workspace",
            status,
            &lease,
            WorkspaceCommitObservation::Unknown("lost"),
        ) else {
            panic!("unknown result must read back");
        };
        assert_eq!(
            (
                key.workspace,
                key.status,
                key.field,
                key.operation,
                key.fence,
                key.member,
                error
            ),
            (
                "workspace",
                status,
                expected_field,
                "workspace:sample:create",
                1,
                "member",
                "lost"
            )
        );
    }
    assert!(matches!(
        workspace_commit_action::<u64>(
            "workspace",
            WorkspaceStatus::Ready,
            &lease,
            WorkspaceCommitObservation::Committed
        ),
        WorkspaceCommitAction::Committed
    ));
    assert!(matches!(
        workspace_commit_action(
            "workspace",
            WorkspaceStatus::Ready,
            &lease,
            WorkspaceCommitObservation::Retry(7)
        ),
        WorkspaceCommitAction::Unavailable(7)
    ));
    assert!(matches!(
        workspace_commit_action(
            "workspace",
            WorkspaceStatus::Ready,
            &lease,
            WorkspaceCommitObservation::Failed(9)
        ),
        WorkspaceCommitAction::Unavailable(9)
    ));
}

#[test]
fn unknown_commit_confirms_exact_readback_only() {
    assert_eq!(
        workspace_commit_confirmation(
            7,
            Some(7),
            |expected, actual| expected == actual,
            "lost reply"
        ),
        Ok(())
    );
    assert_eq!(
        workspace_commit_confirmation(
            7,
            Some(8),
            |expected, actual| expected == actual,
            "lost reply"
        ),
        Err("lost reply")
    );
    assert_eq!(
        workspace_commit_confirmation(
            7,
            None,
            |_, _| panic!("absent record must not compare"),
            "lost reply"
        ),
        Err("lost reply")
    );
}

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
fn terminal_event_preserves_one_exact_payload() {
    assert!(matches!(
        workspace_terminal_event(WorkspaceStatus::Ready, Some(9), Some(8)),
        WorkspaceTerminalEvent::Ready(9)
    ));
    assert!(matches!(
        workspace_terminal_event::<u64, u64>(WorkspaceStatus::Ready, None, Some(8)),
        WorkspaceTerminalEvent::MissingCommit
    ));
    assert!(matches!(
        workspace_terminal_event(WorkspaceStatus::Failed, Some(9), Some(8)),
        WorkspaceTerminalEvent::Failed(8)
    ));
    assert!(matches!(
        workspace_terminal_event::<u64, u64>(WorkspaceStatus::Removed, None, None),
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
    assert_eq!(workspace_commit_confirmation(true, "lost reply"), Ok(()));
    assert_eq!(
        workspace_commit_confirmation(false, "lost reply"),
        Err("lost reply")
    );
}

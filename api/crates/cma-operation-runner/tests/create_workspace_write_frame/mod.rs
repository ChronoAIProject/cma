use cma_operation_runner::fenced_timeout::{
    create_workspace_publication::WorkspaceTerminalSelection, create_workspace_write_frame::*,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

#[test]
fn publication_guard_keeps_exact_coordinates_and_clock() {
    let mut lease = ActiveOpLease::successor(
        None,
        "workspace:w:create".into(),
        MajorOpKind::CreateWorkspace,
        "member".into(),
        1000,
    )
    .unwrap();
    let guard = |lease: &ActiveOpLease, selection: WorkspaceTerminalSelection<u64>| {
        let result = workspace_publication_guard("workspace", 7, lease, &selection, 19, 23);
        assert_eq!(
            (
                result.workspace,
                result.revision,
                result.operation,
                result.member,
                result.fence,
                result.deadline_at_ms,
                result.phase,
                result.work,
                result.target
            ),
            (
                "workspace",
                7,
                lease.op_id.as_str(),
                lease.owner_member.as_str(),
                lease.op_fence,
                lease.deadline_at_ms,
                lease.phase,
                19,
                23
            )
        );
        assert_eq!(
            (
                result.clock_comparison,
                result.clock_conversion,
                result.server_clock,
                result.lease_clock_field
            ),
            ("$lt", "$toLong", "$$NOW", "$op_lease.lease_until_ms")
        );
        assert_eq!(
            (
                result.cleanup_execution_field,
                result.cleanup_admission_field,
                result.cleanup_exists
            ),
            (
                "channel_reuse_cleanup_execution",
                "owned_workspace_cleanup_admission_v1",
                false
            )
        );
        (result.from, result.kind, result.deadline_clock_field)
    };
    assert_eq!(
        guard(&lease, WorkspaceTerminalSelection::Ready),
        (
            "preparing",
            "create_workspace",
            Some("$op_lease.deadline_at_ms")
        )
    );
    assert_eq!(
        guard(&lease, WorkspaceTerminalSelection::Failed(11)),
        ("preparing", "create_workspace", None)
    );
    assert_eq!(
        guard(&lease, WorkspaceTerminalSelection::Removed),
        (
            "removing",
            "remove_workspace",
            Some("$op_lease.deadline_at_ms")
        )
    );
    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        guard(&lease, WorkspaceTerminalSelection::Removed),
        ("removing", "remove_workspace", None)
    );
}

#[test]
fn terminal_write_keeps_discarded_witness_and_clears_custody() {
    let ready = workspace_terminal_write::<u64, u64, u64>(
        &WorkspaceTerminalSelection::Ready,
        19,
        WorkspaceDiscardWitness::Unread,
    );
    assert!(matches!(
        ready,
        WorkspaceTerminalWrite::Fenced {
            fields: 19,
            unset_pod: "workspace_effect_predecessor_pod_v1"
        }
    ));
    let read = workspace_terminal_write::<u64, u64, u64>(
        &WorkspaceTerminalSelection::Failed(7),
        19,
        WorkspaceDiscardWitness::Unread,
    );
    assert!(matches!(
        read,
        WorkspaceTerminalWrite::ReadDiscarded {
            fields: 19,
            field: "op_lease"
        }
    ));
    let discard = workspace_terminal_write::<u64, u64, u64>(
        &WorkspaceTerminalSelection::Failed(7),
        19,
        WorkspaceDiscardWitness::Read(Ok(23)),
    );
    assert!(matches!(
        discard,
        WorkspaceTerminalWrite::Discard {
            fields: 19,
            retained: 23,
            retained_field: "discarded_initialization_lease",
            unset_lease: "op_lease",
            unset_claim: "workspace_operation_claim",
            unset_target: "workspace_effect_target",
            unset_pod: "workspace_effect_predecessor_pod_v1"
        }
    ));
    let corrupt = workspace_terminal_write::<u64, u64, u64>(
        &WorkspaceTerminalSelection::Failed(7),
        19,
        WorkspaceDiscardWitness::Read(Err(29)),
    );
    assert!(matches!(corrupt, WorkspaceTerminalWrite::Corrupt(29)));
    let removed = workspace_terminal_write::<u64, u64, u64>(
        &WorkspaceTerminalSelection::Removed,
        19,
        WorkspaceDiscardWitness::Read(Err(29)),
    );
    assert!(matches!(
        removed,
        WorkspaceTerminalWrite::Fenced { fields: 19, .. }
    ));
}

#[test]
fn terminal_ack_requires_applied_write_before_event() {
    assert!(
        workspace_terminal_ack::<u64, u64>(WorkspaceWriteObservation::Fenced(Ok(
            WorkspaceFencedWrite::Applied
        )))
        .is_ok()
    );
    assert!(workspace_terminal_ack::<u64, u64>(WorkspaceWriteObservation::Discard(Ok(1))).is_ok());
    for count in [0, 2, 3] {
        assert!(matches!(
            workspace_terminal_ack::<u64, u64>(WorkspaceWriteObservation::Discard(Ok(count))),
            Err(WorkspaceWriteFailure::Conflict)
        ));
    }
    for outcome in [
        WorkspaceFencedWrite::Stale,
        WorkspaceFencedWrite::Superseded,
    ] {
        assert!(matches!(
            workspace_terminal_ack::<u64, u64>(WorkspaceWriteObservation::Fenced(Ok(outcome))),
            Err(WorkspaceWriteFailure::Conflict)
        ));
    }
    assert!(matches!(
        workspace_terminal_ack::<u64, u64>(WorkspaceWriteObservation::Discard(Err(31))),
        Err(WorkspaceWriteFailure::Driver(31))
    ));
    assert!(matches!(
        workspace_terminal_ack::<u64, u64>(WorkspaceWriteObservation::Fenced(Err(37))),
        Err(WorkspaceWriteFailure::Guard(37))
    ));
}

#[test]
fn commit_readback_preserves_decode_and_original_commit_error() {
    assert!(matches!(
        workspace_commit_readback::<u64, u64, u64>(Ok(None), 17),
        WorkspaceCommitReadback::Absent(17)
    ));
    assert!(matches!(
        workspace_commit_readback::<u64, u64, u64>(Ok(Some(7)), 17),
        WorkspaceCommitReadback::Compare {
            observed: 7,
            commit_error: 17
        }
    ));
    assert!(matches!(
        workspace_commit_readback::<u64, u64, u64>(Err(29), 17),
        WorkspaceCommitReadback::ReadFailed(29)
    ));
}

use cma_core_store::agent_tool_open_fence::{
    tool_open_live_fence, tool_open_pending_fence, tool_open_settled_fence, OpenLease,
    PendingOpenFence,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

#[test]
fn live_start_requires_current_execution_and_both_bounds() {
    let lease = OpenLease {
        kind: MajorOpKind::StartAgent,
        phase: OpExecPhase::Executing,
        expires_at: 12,
        deadline_at: 13,
        fence: 19,
    };
    assert_eq!(
        tool_open_live_fence(AgentStatus::Starting, lease, 11),
        Some(19)
    );
    assert_eq!(tool_open_live_fence(AgentStatus::Starting, lease, 12), None);
    assert_eq!(
        tool_open_live_fence(
            AgentStatus::Starting,
            OpenLease {
                deadline_at: 11,
                ..lease
            },
            11
        ),
        None
    );
    assert_eq!(
        tool_open_live_fence(
            AgentStatus::Starting,
            OpenLease {
                phase: OpExecPhase::FencingRollback,
                ..lease
            },
            11
        ),
        None
    );
    assert_eq!(
        tool_open_live_fence(
            AgentStatus::Starting,
            OpenLease {
                kind: MajorOpKind::RestartAgent,
                ..lease
            },
            11
        ),
        None
    );
    assert_eq!(tool_open_live_fence(AgentStatus::Ready, lease, 11), None);
    assert_eq!(
        tool_open_live_fence(AgentStatus::Starting, OpenLease { fence: 0, ..lease }, 11),
        Some(0)
    );
}

#[test]
fn settled_fence_binds_original_positive_generation() {
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
    ] {
        assert!(tool_open_settled_fence(status, false, 17, 17));
    }
    for status in [
        AgentStatus::Starting,
        AgentStatus::Restarting,
        AgentStatus::Failed,
    ] {
        assert!(!tool_open_settled_fence(status, false, 17, 17));
    }
    assert!(!tool_open_settled_fence(AgentStatus::Ready, true, 17, 17));
    assert!(!tool_open_settled_fence(AgentStatus::Ready, false, 17, 16));
    assert!(!tool_open_settled_fence(AgentStatus::Ready, false, 0, 0));
}

#[test]
fn pending_fence_preserves_the_narrow_starting_takeover() {
    let lease = OpenLease {
        kind: MajorOpKind::StartAgent,
        phase: OpExecPhase::Executing,
        expires_at: 12,
        deadline_at: 13,
        fence: 19,
    };
    let expected = PendingOpenFence {
        allow_starting_takeover: true,
        current_origin: 17,
        expected_origin: 17,
        expected_write: 18,
    };
    assert!(tool_open_pending_fence(
        AgentStatus::Starting,
        lease,
        11,
        expected
    ));
    assert!(!tool_open_pending_fence(
        AgentStatus::Restarting,
        lease,
        11,
        expected
    ));
    assert!(!tool_open_pending_fence(
        AgentStatus::Starting,
        lease,
        12,
        expected
    ));
    assert!(!tool_open_pending_fence(
        AgentStatus::Starting,
        OpenLease {
            deadline_at: 11,
            ..lease
        },
        11,
        expected
    ));
    assert!(!tool_open_pending_fence(
        AgentStatus::Starting,
        lease,
        11,
        PendingOpenFence {
            expected_origin: 16,
            ..expected
        }
    ));
    let restart = OpenLease {
        kind: MajorOpKind::RestartAgent,
        ..lease
    };
    assert!(!tool_open_pending_fence(
        AgentStatus::Restarting,
        restart,
        11,
        expected
    ));
    assert!(tool_open_pending_fence(
        AgentStatus::Restarting,
        restart,
        11,
        PendingOpenFence {
            expected_write: 19,
            ..expected
        }
    ));
    assert!(!tool_open_pending_fence(
        AgentStatus::Starting,
        lease,
        11,
        PendingOpenFence {
            allow_starting_takeover: false,
            ..expected
        }
    ));
    assert!(!tool_open_pending_fence(
        AgentStatus::Starting,
        lease,
        11,
        PendingOpenFence {
            expected_write: 20,
            ..expected
        }
    ));
}

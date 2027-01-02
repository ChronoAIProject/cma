use cma_sandbox_domain::{
    connection_recovery::{agent_reattaches, ConversationText, ReattachAgent, ReattachLease},
    lease::MajorOpKind,
    status::AgentStatus,
    OpExecPhase,
};

const READY: ReattachAgent = ReattachAgent {
    status: AgentStatus::Ready,
    conversation: Some(ConversationText {
        bytes: 512,
        trimmed_bytes: 1,
    }),
    runtime_generation: Some(1),
    stop_requested: false,
    operation_fence: 7,
    lease: None,
};
const TURN: ReattachLease = ReattachLease {
    kind: MajorOpKind::Turn,
    phase: OpExecPhase::Executing,
    fence: 7,
};

#[test]
fn only_a_quiet_or_running_turn_reattaches() {
    let accepts = |lease| {
        agent_reattaches(&ReattachAgent {
            lease: Some(lease),
            ..READY
        })
    };
    assert!(agent_reattaches(&READY) && accepts(TURN));
    for fence in [0, 6, 8] {
        assert!(!accepts(ReattachLease { fence, ..TURN }), "{fence}");
    }
    assert!(!accepts(ReattachLease {
        kind: MajorOpKind::StopAgent,
        ..TURN
    }));
    assert!(!accepts(ReattachLease {
        phase: OpExecPhase::FencingRollback,
        ..TURN
    }));

    for status in [AgentStatus::Working, AgentStatus::WaitingApproval] {
        assert!(agent_reattaches(&ReattachAgent { status, ..READY }));
    }
    for status in [AgentStatus::Starting, AgentStatus::Failed] {
        assert!(!agent_reattaches(&ReattachAgent { status, ..READY }));
    }
    let text = |bytes, trimmed_bytes| {
        Some(ConversationText {
            bytes,
            trimmed_bytes,
        })
    };
    for conversation in [None, text(0, 0), text(3, 0), text(513, 513)] {
        assert!(!agent_reattaches(&ReattachAgent {
            conversation,
            ..READY
        }));
    }
    for runtime_generation in [None, Some(0)] {
        assert!(!agent_reattaches(&ReattachAgent {
            runtime_generation,
            ..READY
        }));
    }
    assert!(!agent_reattaches(&ReattachAgent {
        stop_requested: true,
        ..READY
    }));
}

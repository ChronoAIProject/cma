use cma_sandbox_domain::{agent_transition::settlement::*, status::AgentStatus, SandboxModelError};

#[test]
fn checks_agent_refusal_order_and_exact_postimage() {
    let ready = AgentTransitionEvidence {
        status: AgentStatus::Starting,
        next: AgentStatus::Ready,
        revision: 7,
        requested_stop: None,
        reason: None,
        has_conversation: true,
        has_generation: true,
        has_ready_at: false,
        at: "settled",
    };
    assert!(matches!(
        agent_transition_frame(AgentTransitionEvidence {
            status: AgentStatus::Deleted,
            reason: Some("owner"),
            ..ready
        }),
        Err(SandboxModelError::InvalidValue {
            field: "agent.stop_reason"
        })
    ));
    assert!(matches!(
        agent_transition_frame(AgentTransitionEvidence {
            has_generation: false,
            revision: u64::MAX,
            ..ready
        }),
        Err(SandboxModelError::InvalidValue {
            field: "agent.conversation_id"
        })
    ));
    assert_eq!(
        agent_transition_frame(AgentTransitionEvidence {
            status: AgentStatus::Deleted,
            has_generation: false,
            ..ready
        }),
        Err(SandboxModelError::InvalidTransition {
            resource: "agent",
            from: "deleted",
            to: "ready",
        })
    );
    assert!(matches!(
        agent_transition_frame(AgentTransitionEvidence {
            revision: u64::MAX,
            ..ready
        }),
        Err(SandboxModelError::InvalidValue {
            field: "agent.revision"
        })
    ));
    assert_eq!(
        agent_transition_frame(ready).unwrap(),
        AgentTransitionFrame {
            status: AgentStatus::Ready,
            revision: 8,
            updated_at: "settled",
            fields: AgentTransitionFields::Ready,
        }
    );
    let stop = AgentTransitionEvidence {
        status: AgentStatus::Stopping,
        next: AgentStatus::Stopped,
        requested_stop: Some("owner"),
        reason: Some("owner"),
        ..ready
    };
    assert_eq!(
        agent_transition_frame(stop).unwrap().fields,
        AgentTransitionFields::Stopped { reason: "owner" }
    );
    assert!(matches!(
        agent_transition_frame(AgentTransitionEvidence {
            requested_stop: Some("operator"),
            ..stop
        }),
        Err(SandboxModelError::InvalidValue {
            field: "agent.stop_reason"
        })
    ));
    assert_eq!(
        agent_transition_frame(AgentTransitionEvidence {
            has_ready_at: true,
            ..ready
        })
        .unwrap()
        .fields,
        AgentTransitionFields::Keep
    );
}

#[test]
fn resets_attempts_and_custody_at_the_exact_time() {
    let work = agent_work_settlement::<_, u64, u64, u64>("ready");
    assert_eq!(work.ready_at, "ready");
    assert_eq!(work.attempts, 0);
    assert!(work.lease.is_none());
    assert!(work.cleanup_not_before.is_none());
    assert!(work.op_lease.is_none());
}

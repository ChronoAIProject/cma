use cma_core_store::create_rollback::prepared_startup::{
    unpublished_prepared_agent, unpublished_prepared_startup,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

use layer2_core::sandbox::{AgentOrigin, AgentStopReason};

#[test]
fn only_the_original_unopened_start_can_publish_ready() {
    let original = || LeaseObservation {
        id: "admitted",
        kind: MajorOpKind::StartAgent,
        fence: 1,
        owner: "holder",
        until_ms: 500,
        deadline_ms: 1_000,
        phase: OpExecPhase::Executing,
        origin: 1,
    };
    let starting = AgentStatus::Starting;
    let stop = 1u64;
    let allowed = unpublished_prepared_startup::<u64>;
    assert!(allowed("admitted", &original(), starting, None, None, None));
    for (status, requested_stop, conversation, generation) in [
        (AgentStatus::Ready, None, None, None),
        (starting, Some(&stop), None, None),
        (starting, None, Some("opened"), None),
        (starting, None, None, Some(1)),
    ] {
        assert!(!allowed(
            "admitted",
            &original(),
            status,
            requested_stop,
            conversation,
            generation
        ));
    }
    for foreign in [
        LeaseObservation {
            id: "other",
            ..original()
        },
        LeaseObservation {
            kind: MajorOpKind::ClaimPreparedSandbox,
            ..original()
        },
        LeaseObservation {
            fence: 2,
            ..original()
        },
        LeaseObservation {
            origin: 2,
            ..original()
        },
        LeaseObservation {
            phase: OpExecPhase::FencingRollback,
            ..original()
        },
    ] {
        assert!(!allowed("admitted", &foreign, starting, None, None, None));
    }
}

#[test]
fn unpublished_startup_uses_the_real_agent_and_lease() {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Starting;
    agent.ready_at = None;
    agent.conversation.conversation_id = None;
    agent.conversation.runtime_generation = None;
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "original-start".into(),
    };
    let lease = ActiveOpLease::successor(
        None,
        "original-start".into(),
        MajorOpKind::StartAgent,
        "holder".into(),
        1_000,
    )
    .unwrap();
    assert!(unpublished_prepared_agent(&agent, &lease));
    let mut foreign = lease.clone();
    foreign.op_id = "foreign-start".into();
    assert!(!unpublished_prepared_agent(&agent, &foreign));

    let mut changed = agent.clone();
    changed.requested_stop_reason = Some(AgentStopReason::Owner);
    assert!(!unpublished_prepared_agent(&changed, &lease));
    let mut changed = agent.clone();
    changed.conversation.conversation_id = Some("open-conversation".into());
    assert!(!unpublished_prepared_agent(&changed, &lease));
    let mut changed = agent.clone();
    changed.conversation.runtime_generation = Some(7);
    assert!(!unpublished_prepared_agent(&changed, &lease));

    agent.origin = AgentOrigin::Manual;
    assert!(!unpublished_prepared_agent(&agent, &lease));
    let ingress_key = layer2_core::DeterministicKeyTree::ingress_scope_key(
        agent.owner.as_str(),
        "start_agent",
        &agent.creation_key,
    );
    let mut ingress = lease;
    ingress.op_id = ingress_key;
    assert!(unpublished_prepared_agent(&agent, &ingress));
}

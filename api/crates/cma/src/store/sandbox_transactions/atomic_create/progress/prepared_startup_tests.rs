use super::matches_unpublished_prepared_agent;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    AgentOrigin, AgentStatus, AgentStopReason,
};

#[test]
fn unpublished_startup_uses_the_real_agent_and_lease() {
    let mut agent = crate::store::agent_log_segments::mongo_tests::fixtures::agent();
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
    assert!(matches_unpublished_prepared_agent(&agent, &lease));
    let mut foreign = lease.clone();
    foreign.op_id = "foreign-start".into();
    assert!(!matches_unpublished_prepared_agent(&agent, &foreign));

    let mut changed = agent.clone();
    changed.requested_stop_reason = Some(AgentStopReason::Owner);
    assert!(!matches_unpublished_prepared_agent(&changed, &lease));
    let mut changed = agent.clone();
    changed.conversation.conversation_id = Some("open-conversation".into());
    assert!(!matches_unpublished_prepared_agent(&changed, &lease));
    let mut changed = agent.clone();
    changed.conversation.runtime_generation = Some(7);
    assert!(!matches_unpublished_prepared_agent(&changed, &lease));

    agent.origin = AgentOrigin::Manual;
    assert!(!matches_unpublished_prepared_agent(&agent, &lease));
    let ingress_key = layer2_core::DeterministicKeyTree::ingress_scope_key(
        agent.owner.as_str(),
        "start_agent",
        &agent.creation_key,
    );
    let mut ingress = lease;
    ingress.op_id = ingress_key;
    assert!(matches_unpublished_prepared_agent(&agent, &ingress));
}

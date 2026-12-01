use super::*;

pub(super) fn conversation_agent_for_rules(id: &str) -> Agent {
    let mut agent = agent_for_worker(id, NOW);
    agent.status = AgentStatus::Ready;
    agent.conversation.conversation_id = Some(format!("conversation-{id}"));
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.last_seq = 2;
    agent.work = AgentWorkState::settled(NOW.into());
    agent.ready_at = Some(NOW.into());
    agent.validate_conversation().unwrap();
    agent
}

pub(super) fn begin_conversation_turn(mut agent: Agent) -> AgentConversationMutation {
    let expected_agent_revision = agent.revision;
    let expected_last_seq = agent.conversation.last_seq;
    let turn_sequence = expected_last_seq + 1;
    agent
        .transition(AgentStatus::Working, NOW.into(), None)
        .unwrap();
    agent.conversation.active_turn = Some(turn_sequence);
    agent.conversation.last_seq += 2;
    AgentConversationMutation {
        settings_fence: None,
        command_claim: None,
        execution_fence: None,
        trigger_execution_fence: None,
        admission_guard: None,
        expected_agent_revision,
        expected_last_seq,
        runtime_generation: 1,
        agent,
        appended_at: NOW.into(),
        agent_logs: vec![
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "Inspect the durable state.".into(),
            },
        ],
    }
}

pub(super) async fn begin_stored_conversation_turn(
    store: &MongoSandboxStore,
    agent: Agent,
) -> AgentConversationMutation {
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let mut mutation = begin_conversation_turn(agent);
    mutation.admission_guard = Some(layer2_core::sandbox::store::SandboxMutationGuard::capture(
        &parent,
    ));
    mutation
}

pub(super) async fn claim_interaction_fence(store: &MongoSandboxStore, id: &AgentId) -> Agent {
    use layer2_core::agent_ownership::{
        Authority, OwnershipToken, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use std::time::{Duration, SystemTime};

    let agent = store.get_agent(id).await.unwrap().unwrap();
    let candidate = ScopedCandidate {
        id: id.clone(),
        shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
        sandbox_id: agent.sandbox_id,
        placement_revision: 1,
    };
    let buckets = [candidate.shard_id];
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: candidate.placement_revision,
    };
    let mut authority = Authority::new(
        OwnershipToken {
            agent_id: id.clone(),
            instance_id: scope.member_instance_id.into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + Duration::from_secs(60),
    );
    let (claimed, _, _, _, lease, _, _) = authority
        .run(store.claim_scoped_agent_control(&scope, &candidate, SystemTime::now()))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    assert_eq!(claimed.status, AgentStatus::Stopping);
    assert_eq!(claimed.operation_lease(), Some(&lease));
    claimed
}

use super::*;
use layer2_core::sandbox::AgentEffect;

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
    let authority = Authority::new(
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

pub(in crate::store) async fn ready_conversation_fixture(
    store: &MongoSandboxStore,
    suffix: &str,
) -> Agent {
    use layer2_core::sandbox::store::{AgentStartupPublication, AgentStartupReady};
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, MutationProvenance, OpenAgentCompletePayload,
        RuntimeIdentity, WorktreeTarget,
    };

    let claimed = super::common_fixtures::claim_startup_fixture(store, suffix).await;
    let effect_key = claimed
        .lease
        .effect_keys(claimed.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    let base = claimed.workspace.resolved_commit.clone().unwrap();
    let payload = OpenAgentCompletePayload {
        rt_op_id: effect_key.clone(),
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(claimed.agent.id.to_string()),
            worktree: WorktreeTarget {
                workspace: claimed.workspace.name.clone(),
                name: claimed.worktree.name.clone(),
            },
            base: base.clone(),
            files: vec![],
            symlinks: vec![],
            skills: vec![],
        },
        launch: AgentProcessPlan {
            program: "fixture-agent".into(),
            args: vec![],
            env: Default::default(),
        },
    };
    let runtime = claimed.sandbox.runtime.as_ref().unwrap();
    assert!(runtime.valid_boot_id());
    let provenance = MutationProvenance {
        originating_fence: claimed.lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: claimed.sandbox.id.to_string(),
            generation: runtime.provision_generation.unwrap(),
            home_identity: claimed
                .sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            boot_id: runtime.boot_id.clone().unwrap(),
        },
        workspace_id: Some(claimed.workspace.id.to_string()),
    };
    // Record the synthetic receiver request against the exact claimed startup.
    let recorded = store
        .agents
        .update_one(
            doc! {
                "_id": claimed.agent.id.as_str(),
                "status": "starting",
                "op_lease.op_id": &claimed.lease.op_id,
                "op_lease.op_kind": "start_agent",
                "op_lease.op_fence": i64::try_from(claimed.lease.op_fence).unwrap(),
                "op_lease.owner_member": &claimed.lease.owner_member,
                "op_lease.phase": "executing",
                "startup_receiver_epoch": crate::store::sandbox_mongo::record_bson(&claimed.receiver_epoch).unwrap(),
                "startup_open_payload": {"$exists": false},
                "startup_open_provenance": {"$exists": false},
            },
            doc! {"$set": {
                "startup_open_payload": crate::store::sandbox_mongo::record_bson(&payload).unwrap(),
                "startup_open_provenance": crate::store::sandbox_mongo::record_bson(&provenance).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(recorded.matched_count, 1);
    assert_eq!(recorded.modified_count, 1);
    let proof = AgentStartupReady {
        agent_id: claimed.agent.id.clone(),
        open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        authority_fence: claimed.lease.op_fence,
        runtime_generation: 1,
        conversation_id: format!("conversation-{suffix}"),
        worktree_path: claimed.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claimed.worktree.name),
        worktree_base_commit: base,
        effect_key,
    };
    assert_eq!(
        store
            .publish_startup_ready(&claimed, &proof, NOW)
            .await
            .unwrap(),
        AgentStartupPublication::Committed,
    );
    let ready = store.get_agent(&claimed.agent.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    ready
}

pub(super) fn ready_publication_claim(mut agent: Agent, conversation_id: &str) -> Agent {
    agent.conversation.conversation_id = Some(conversation_id.into());
    agent.conversation.runtime_generation = Some(1);
    agent.work.receipts = [
        (
            AgentEffect::AddWorktree,
            format!("worktree:{}:add:v1", agent.worktree_id),
        ),
        (
            AgentEffect::MaterializeHome,
            format!("agent:{}:home:create:v1", agent.id),
        ),
        (
            AgentEffect::OpenConversation,
            format!("agent:{}:open:v1", agent.id),
        ),
    ]
    .into_iter()
    .map(|(effect, operation_id)| AgentWorkReceipt {
        effect,
        operation_id,
        request_sha256: "a".repeat(64),
        completed_at: NOW.into(),
    })
    .collect();
    agent
}

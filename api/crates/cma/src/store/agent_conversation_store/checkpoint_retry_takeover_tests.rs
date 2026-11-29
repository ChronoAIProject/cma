use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    spawn_update_task, LiveAgentAttachmentIdentity,
};
use layer2_core::agent_ownership::{
    candidates, Authority, Member, Membership, OwnershipCoordinator, OwnershipStore,
    DEFAULT_MAX_OWNED_AGENTS, PROTOCOL_VERSION,
};

fn member(instance: &str) -> Member {
    Member {
        instance_id: instance.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://owner.invalid".into(),
        expires_at_ms: 1,
        draining: false,
        owned_agents: 0,
        max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
    }
}

async fn receiver(
    agent: &Agent,
    authority: &Arc<Authority>,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> mpsc::Sender<ConversationUpdate> {
    let (activate, activated) = tokio::sync::oneshot::channel();
    let (send, updates) = mpsc::channel(2);
    authority
        .run(async { spawn_update_task(Weak::new(), activated, updates, recorder) })
        .await
        .unwrap();
    activate
        .send(LiveAgentAttachmentIdentity {
            agent_id: agent.id.clone(),
            conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            runtime_generation: agent.conversation.runtime_generation.unwrap(),
            authority_fence: authority.token.epoch,
            nonce: authority.token.epoch,
        })
        .unwrap();
    send
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn former_receiver_cannot_publish_or_ack_preflight_retry_after_takeover() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!("cma_retry_takeover_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    options.default_database = Some(name.clone());
    let client = Client::with_options(options).unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    let off = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = super::super::anchor::working_with_worktree(&off, "sbx_retry_takeover").await;
    let store = off
        .enable_agent_ownership("manager-a".into())
        .await
        .unwrap()
        .with_segment_adoption_enabled(true);
    let ownership = store.agent_ownership.as_ref().unwrap();
    // Register the lower-ranked manager first. When the preferred manager
    // arrives it can claim a released Agent without draining its former owner.
    let proposed = Membership {
        now_ms: 0,
        members: vec![member("manager-a"), member("manager-b")],
    };
    let order = candidates(&agent.id, &proposed, None).unwrap();
    let first_coordinator = OwnershipCoordinator::register(ownership.clone(), order[1].clone())
        .await
        .unwrap();
    let first_store = {
        let mut store = store.clone();
        store.agent_manager_instance = Some(first_coordinator.instance_id.clone());
        store
    };
    let first = first_coordinator.acquire(&agent.id).await.unwrap().unwrap();
    let (errors, mut failed) = mpsc::unbounded_channel();
    let barrier = Arc::new(RetryBarrier {
        recorder: DurableAgentUpdateRecorder::new(Arc::new(first_store)),
        first: AtomicBool::new(true),
        errors,
        release: Notify::new(),
    });
    let (first_ack, mut first_output) = mpsc::channel(2);
    let stream = uuid::Uuid::new_v4().to_string();
    let retained = |cursor, update: ConversationUpdate, ack| ConversationUpdate::RuntimeOutput {
        receipt: RuntimeOutputReceipt::new(
            RuntimeOutputSource {
                stream_id: stream.clone(),
                cursor,
                native_conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                payload_sha256: format!("{cursor:064x}"),
            },
            ack,
        ),
        update: Some(Box::new(update).into()),
    };
    let terminal = || ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn));
    let old = receiver(&agent, &first, barrier.clone()).await;
    old.send(retained(
        1,
        ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
            ContentChunk::new(ContentBlock::from("retained answer"))
                .message_id(MessageId::new("reply")),
        )),
        first_ack.clone(),
    ))
    .await
    .unwrap();
    let within = Duration::from_secs(5);
    assert_eq!(
        tokio::time::timeout(within, first_output.recv())
            .await
            .unwrap()
            .unwrap()
            .cursor,
        1
    );

    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": { "times": 1_i32 },
            "data": { "failCommands": ["aggregate"], "appName": &name, "errorCode": 50_i32 },
        })
        .await
        .unwrap();
    old.send(retained(2, terminal(), first_ack)).await.unwrap();
    let preflight = tokio::time::timeout(within, failed.recv()).await;
    admin
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    assert!(preflight
        .unwrap()
        .unwrap()
        .contains("Agent log adoption preflight is unavailable"));
    assert!(first_output.try_recv().is_err());

    ownership.release(&first.token).await.unwrap();
    let successor_coordinator = OwnershipCoordinator::register(ownership.clone(), order[0].clone())
        .await
        .unwrap();
    let successor = successor_coordinator
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap();
    assert!(successor.token.epoch > first.token.epoch);
    // Keep the former manager eligible for other Agents so only the stale
    // Agent epoch can account for the transaction refusal.
    let membership = ownership
        .heartbeat(&first.token.instance_id, false)
        .await
        .unwrap();
    assert!(membership.members.iter().any(|member| {
        member.instance_id == first.token.instance_id && member.can_claim(membership.now_ms)
    }));
    let mut successor_store = store.clone();
    successor_store.agent_manager_instance = Some(successor.token.instance_id.clone());
    successor
        .run(super::super::anchor::publish_connection(
            &successor_store,
            &agent.id,
        ))
        .await
        .unwrap();
    let before = store
        .agent_message_snapshot(&agent.id)
        .await
        .unwrap()
        .unwrap();
    let history = store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert!(before.agent.conversation.last_seq > agent.conversation.last_seq);
    assert_eq!(
        before.agent.conversation.active_turn,
        agent.conversation.active_turn
    );
    assert_eq!(
        before
            .checkpoint
            .as_ref()
            .unwrap()
            .output
            .as_ref()
            .unwrap()
            .cursor,
        1
    );

    // The old process has yet to observe revocation. Give its live consumer
    // time to retry so the durable transaction fence must refuse publication.
    assert!(first.is_current());
    barrier.release.notify_one();
    let retry = tokio::time::timeout(within, failed.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        retry.contains("conversation changed during every commit attempt"),
        "{retry}"
    );
    assert!(first.is_current());
    assert!(first_output.try_recv().is_err());
    assert_eq!(
        store.agent_message_snapshot(&agent.id).await.unwrap(),
        Some(before)
    );
    assert_eq!(store.agent_log(&agent.id, 0, 100).await.unwrap(), history);
    first.revoke();
    tokio::time::timeout(within, old.closed()).await.unwrap();
    assert!(first_output.recv().await.is_none());

    let (new_ack, mut new_output) = mpsc::channel(2);
    let new = receiver(
        &agent,
        &successor,
        DurableAgentUpdateRecorder::new(Arc::new(successor_store)),
    )
    .await;
    new.send(retained(2, terminal(), new_ack)).await.unwrap();
    assert_eq!(
        tokio::time::timeout(within, new_output.recv())
            .await
            .unwrap()
            .unwrap()
            .cursor,
        2
    );
    drop(new);
    assert!(tokio::time::timeout(within, new_output.recv())
        .await
        .unwrap()
        .is_none());
    let advanced = store
        .agent_message_snapshot(&agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(advanced.agent.conversation.active_turn, None);
    let logs = store.agent_log(&agent.id, 0, 100).await.unwrap();
    let turn = agent.conversation.active_turn.unwrap();
    assert!(logs.starts_with(&history));
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(&entry.kind,
            AgentLogKind::AgentMessage { content } if content == "retained answer"))
            .count(),
        1
    );
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind,
            AgentLogKind::TurnCompleted { turn_sequence } if turn_sequence == turn))
            .count(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

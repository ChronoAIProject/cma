use super::*;
use crate::agent_manager::shard_router::preferred_member;
use crate::sandbox::binding_lifecycle_test_support::{
    spawn_update_task, LiveAgentAttachmentIdentity,
};
use layer2_core::agent_ownership::{
    Authority, Member, Membership, OwnershipCoordinator, OwnershipStore, DEFAULT_MAX_OWNED_AGENTS,
    PROTOCOL_VERSION,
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
    retry_after_takeover(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn successor_acks_durable_receipt_once_after_lost_commit_reply() {
    retry_after_takeover(true).await;
}

async fn retry_after_takeover(lose_terminal_reply: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!("cma_retry_takeover_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    options.default_database = Some(name.clone());
    let ambiguous_replies = Arc::new(AtomicUsize::new(0));
    let observed = ambiguous_replies.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if matches!(event, CommandEvent::Succeeded(reply)
            if reply.command_name == "commitTransaction" && reply.reply.contains_key("writeConcernError"))
        {
            observed.fetch_add(1, Ordering::SeqCst);
        }
    }));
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
    // Register the other manager first. When the assigned manager
    // arrives it can claim a released Agent without draining its former owner.
    let proposed = Membership {
        now_ms: 0,
        members: vec![member("manager-a"), member("manager-b")],
    };
    let placement = store.fixture_agent_placement(&agent).await;
    let assigned = preferred_member(&placement.sandbox_id, &proposed)
        .unwrap()
        .unwrap();
    let initial = proposed
        .members
        .iter()
        .find(|other| other.instance_id != assigned.instance_id)
        .unwrap();
    let first_coordinator = OwnershipCoordinator::register(ownership.clone(), initial.clone())
        .await
        .unwrap();
    let first_store = {
        let mut store = store.clone();
        store.agent_manager_instance = Some(first_coordinator.instance_id.clone());
        store
    };
    let first = first_coordinator
        .acquire_target(&placement)
        .await
        .unwrap()
        .unwrap();
    let (errors, mut failed) = mpsc::unbounded_channel();
    let barrier = Arc::new(RetryBarrier {
        recorder: DurableAgentUpdateRecorder::new(Arc::new(first_store)),
        lose_terminal_reply,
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

    let failure = if lose_terminal_reply {
        // MongoDB executes the commit and returns a write concern error. The
        // barrier drops the recorder's recovered result before it reaches ACK.
        doc! { "failCommands": ["commitTransaction"], "appName": &name,
        "writeConcernError": { "code": 50_i32, "codeName": "MaxTimeMSExpired",
                              "errmsg": "injected uncertain terminal commit" } }
    } else {
        doc! { "failCommands": ["aggregate"], "appName": &name, "errorCode": 50_i32 }
    };
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": { "times": 1_i32 },
            "data": failure,
        })
        .await
        .unwrap();
    let terminal_update = retained(2, terminal(), first_ack);
    let ConversationUpdate::RuntimeOutput { receipt, .. } = &terminal_update else {
        unreachable!();
    };
    let terminal_source = receipt.source.clone();
    old.send(terminal_update).await.unwrap();
    let first_failure = tokio::time::timeout(within, failed.recv()).await;
    admin
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    let first_failure = first_failure.unwrap().unwrap();
    if lose_terminal_reply {
        assert!(
            first_failure.contains("lost terminal commit reply"),
            "{first_failure}"
        );
        assert_eq!(ambiguous_replies.load(Ordering::SeqCst), 1);
    } else {
        assert!(
            first_failure.contains("Agent log adoption preflight is unavailable"),
            "{first_failure}"
        );
    }
    assert!(first_output.try_recv().is_err());
    if lose_terminal_reply {
        let durable = store
            .agent_message_snapshot(&agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(durable.agent.conversation.active_turn, None);
        let checkpoint = durable.checkpoint.unwrap();
        assert_eq!(checkpoint.output.as_ref(), Some(&terminal_source));
        assert!(checkpoint.outcome.turn_closed);
    }

    ownership.release(&first.token).await.unwrap();
    let successor_coordinator = OwnershipCoordinator::register(ownership.clone(), assigned.clone())
        .await
        .unwrap();
    let successor = successor_coordinator
        .acquire_target(&placement)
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
    if !lose_terminal_reply {
        successor
            .run(super::super::anchor::publish_connection(
                &successor_store,
                &agent.id,
            ))
            .await
            .unwrap();
    }
    let before = store
        .agent_message_snapshot(&agent.id)
        .await
        .unwrap()
        .unwrap();
    let history = store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert!(before.agent.conversation.last_seq > agent.conversation.last_seq);
    if !lose_terminal_reply {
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
        // Let the old receiver retry before it sees local revocation so the
        // durable transaction fence must refuse publication.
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
            store
                .agent_message_snapshot(&agent.id)
                .await
                .unwrap()
                .as_ref(),
            Some(&before)
        );
        assert_eq!(store.agent_log(&agent.id, 0, 100).await.unwrap(), history);
    }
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
            .unwrap(),
        terminal_source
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
    if lose_terminal_reply {
        assert_eq!(advanced, before);
        assert_eq!(logs, history);
    } else {
        assert!(logs.starts_with(&history));
    }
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

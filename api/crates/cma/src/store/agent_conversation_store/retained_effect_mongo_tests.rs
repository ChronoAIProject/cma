use super::*;
use crate::sandbox::binding_lifecycle_test_support::{
    drain_connection_output, drain_reopen_output, spawn_update_task, LiveAgentAttachmentIdentity,
};
use layer2_core::sandbox::store::AgentReopenGuard;
use layer2_core::sandbox::{
    AgentConversationError, AgentOutputCoalescePolicy, AgentOutputCommit, AgentUpdateRecorder,
    DurableAgentUpdateRecorder, SandboxCheckpointConversation, SandboxCheckpointRef,
    SandboxImageRotationPhase, SandboxLifecycleOperation, SandboxRotationIdentity,
};
use layer3_adapter::ingress_budget::{
    AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
};
use layer3_adapter::{
    CheckpointReceipt, ContentBlock, ContentChunk, ConversationSnapshot, ConversationUpdate,
    MessageId, PromptIdentity, PromptResponse, RuntimeOutputReceipt, RuntimeOutputSource,
    RuntimeOutputUpdate, SessionUpdate, TurnStopReason, WriterState,
};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::mpsc;

/// Wraps a real MongoDB DurableAgentUpdateRecorder and injects one transient
/// Unavailable failure on the target cursor so consumer retry paths are exercised
/// end-to-end against MongoDB without cloning.
struct TransientOnceRecorder {
    inner: Arc<DurableAgentUpdateRecorder>,
    fail_cursor: u64,
    failed_once: AtomicBool,
    attempts: AtomicUsize,
}

impl TransientOnceRecorder {
    fn new(inner: Arc<DurableAgentUpdateRecorder>, fail_cursor: u64) -> Arc<Self> {
        Arc::new(Self {
            inner,
            fail_cursor,
            failed_once: AtomicBool::new(false),
            attempts: AtomicUsize::new(0),
        })
    }

    fn should_fail(&self, update: &ConversationUpdate) -> bool {
        update
            .delivery_receipt()
            .is_some_and(|receipt| receipt.source.cursor == self.fail_cursor)
            && !self.failed_once.swap(true, Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl AgentUpdateRecorder for TransientOnceRecorder {
    async fn restore_assembly(
        &self,
        id: &AgentId,
        runtime_generation: u64,
        assembly: &mut AgentMessageAssembly,
    ) -> Result<(), AgentConversationError> {
        self.inner
            .restore_assembly(id, runtime_generation, assembly)
            .await
    }

    async fn record_reopen_update(
        &self,
        id: &AgentId,
        guard: &AgentReopenGuard,
        assembly: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        appended_at: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        if self.should_fail(update) {
            return Err(AgentConversationError::Unavailable(
                "transient reopen write conflict".into(),
            ));
        }
        self.inner
            .record_reopen_update(id, guard, assembly, update, appended_at)
            .await
    }

    async fn record_output(
        &self,
        id: &AgentId,
        runtime_generation: u64,
        assembly: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        appended_at: String,
    ) -> Result<AgentOutputCommit, AgentConversationError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        if self.should_fail(update) {
            return Err(AgentConversationError::Unavailable(
                "transient live write conflict".into(),
            ));
        }
        self.inner
            .record_output(id, runtime_generation, assembly, update, appended_at)
            .await
    }

    async fn flush_output(
        &self,
        id: &AgentId,
        runtime_generation: u64,
        assembly: &mut AgentMessageAssembly,
        appended_at: String,
    ) -> Result<Option<RuntimeOutputSource>, AgentConversationError> {
        self.inner
            .flush_output(id, runtime_generation, assembly, appended_at)
            .await
    }

    async fn record_update(
        &self,
        id: &AgentId,
        runtime_generation: u64,
        assembly: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        appended_at: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        if self.should_fail(update) {
            return Err(AgentConversationError::Unavailable(
                "transient connection write conflict".into(),
            ));
        }
        self.inner
            .record_update(id, runtime_generation, assembly, update, appended_at)
            .await
    }
}

fn admitted_policy() -> IngressOwnershipPolicy {
    let root = IngressBudget::new(256 * 1024);
    let plan = |n| AllocationPlan::new("mongo retained effect", &[n]).unwrap();
    IngressOwnershipPolicy::new(
        root,
        ClassBounds::new(256 * 1024, plan(16 * 1024), plan(16 * 1024)).unwrap(),
    )
    .unwrap()
}

fn admitted_frame(
    policy: &IngressOwnershipPolicy,
    stream_id: &str,
    native_conversation_id: &str,
    cursor: u64,
    ack: mpsc::Sender<RuntimeOutputSource>,
    effect: Option<ConversationUpdate>,
) -> ConversationUpdate {
    let plan = AllocationPlan::new("mongo admitted delivery", &[4096]).unwrap();
    let owned = policy
        .reserve(IngressClass::Data, plan)
        .unwrap()
        .initialize(|| ConversationUpdate::RuntimeOutput {
            receipt: RuntimeOutputReceipt::new(
                RuntimeOutputSource {
                    stream_id: stream_id.to_owned(),
                    cursor,
                    native_conversation_id: native_conversation_id.to_owned(),
                    payload_sha256: format!("{cursor:064x}"),
                },
                ack,
            ),
            update: effect.map(|update| RuntimeOutputUpdate::new(update, true)),
        });
    ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::from_admitted(owned))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn admitted_retained_effect_commits_retries_and_acks_across_live_connection_and_reopen() {
    let policy = admitted_policy();
    let stream_id = uuid::Uuid::new_v4().to_string();

    // 1. Live updates consumer (live_agents/updates.rs): quiet coalescing + transient retry + ACK.
    let (client, name, store) = database().await;
    let agent = working(&store, "sbx_retained_live").await;
    let store = Arc::new(store);
    let native = agent.conversation.conversation_id.clone().unwrap();
    let turn = agent.conversation.active_turn.unwrap();
    let live_recorder = TransientOnceRecorder::new(
        DurableAgentUpdateRecorder::with_output_policy(
            store.clone(),
            Arc::default(),
            None,
            false,
            false,
            Some(AgentOutputCoalescePolicy::new(Duration::from_millis(500), 8).unwrap()),
        ),
        3,
    );
    let (activate, activated) = tokio::sync::oneshot::channel();
    let (send, updates) = mpsc::channel(8);
    let (ack_tx, mut ack_rx) = mpsc::channel(8);
    let task = spawn_update_task(Weak::new(), activated, updates, live_recorder.clone());
    activate
        .send(LiveAgentAttachmentIdentity {
            agent_id: agent.id.clone(),
            conversation_id: native.clone(),
            runtime_generation: 1,
            authority_fence: 1,
            nonce: 1,
        })
        .unwrap();
    send.send(admitted_frame(
        &policy,
        &stream_id,
        &native,
        1,
        ack_tx.clone(),
        None,
    ))
    .await
    .unwrap();
    send.send(admitted_frame(
        &policy,
        &stream_id,
        &native,
        2,
        ack_tx.clone(),
        None,
    ))
    .await
    .unwrap();
    let chunk = ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
        ContentChunk::new(ContentBlock::from("mongo retained answer"))
            .message_id(MessageId::new("reply")),
    ));
    send.send(admitted_frame(
        &policy,
        &stream_id,
        &native,
        3,
        ack_tx.clone(),
        Some(chunk),
    ))
    .await
    .unwrap();
    let ack3 = tokio::time::timeout(Duration::from_secs(10), ack_rx.recv())
        .await
        .expect("cursor 3 committed and ACKed after transient retry")
        .unwrap();
    assert_eq!(ack3.cursor, 3);
    assert!(live_recorder.failed_once.load(Ordering::SeqCst));
    let terminal = ConversationUpdate::TurnEndedForPrompt {
        prompt_id: PromptIdentity::new(&native, 1, turn),
        response: PromptResponse::new(TurnStopReason::EndTurn),
    };
    send.send(admitted_frame(
        &policy,
        &stream_id,
        &native,
        4,
        ack_tx,
        Some(terminal),
    ))
    .await
    .unwrap();
    let ack4 = tokio::time::timeout(Duration::from_secs(10), ack_rx.recv())
        .await
        .expect("cursor 4 terminal committed and ACKed")
        .unwrap();
    assert_eq!(ack4.cursor, 4);
    task.abort();

    let checkpoint = store
        .agent_message_checkpoint(&agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(checkpoint.version, 1);
    assert_eq!(checkpoint.output.as_ref().unwrap().cursor, 4);
    let logs = store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert!(logs.iter().any(
        |entry| matches!(&entry.kind, AgentLogKind::AgentMessage { content } if content == "mongo retained answer")
    ));
    assert!(logs
        .iter()
        .any(|entry| matches!(entry.kind, AgentLogKind::TurnCompleted { turn_sequence } if turn_sequence == turn)));

    // 2. Connection output drain (agent_worker/connection_output.rs): retry + durable commit + ACK.
    let (_parent2, ready) = fixture(&store, "sbx_retained_conn").await;
    let ready_native = ready.conversation.conversation_id.clone().unwrap();
    let conn_stream = uuid::Uuid::new_v4().to_string();
    let conn_recorder =
        TransientOnceRecorder::new(DurableAgentUpdateRecorder::new(store.clone()), 1);
    let (conn_tx, mut conn_rx) = mpsc::channel(4);
    let (conn_ack_tx, mut conn_ack_rx) = mpsc::channel(4);
    conn_tx
        .send(admitted_frame(
            &policy,
            &conn_stream,
            &ready_native,
            1,
            conn_ack_tx,
            None,
        ))
        .await
        .unwrap();
    let (finish_conn, conn_finished) = tokio::sync::oneshot::channel();
    let waiter = tokio::spawn(async move {
        let acked = tokio::time::timeout(Duration::from_secs(10), conn_ack_rx.recv())
            .await
            .expect("connection output ACKed after retry")
            .unwrap();
        assert_eq!(acked.cursor, 1);
        finish_conn.send(()).unwrap();
    });
    drain_connection_output(
        async {
            conn_finished.await.unwrap();
            Ok(())
        },
        &mut conn_rx,
        conn_recorder.as_ref(),
        &ready.id,
        1,
        &ready_native,
    )
    .await
    .unwrap();
    waiter.await.unwrap();
    assert!(conn_recorder.failed_once.load(Ordering::SeqCst));
    assert_eq!(
        store
            .agent_message_checkpoint(&ready.id)
            .await
            .unwrap()
            .unwrap()
            .output
            .unwrap()
            .cursor,
        1
    );

    // 3. Reopen output drain (worker/lifecycle/reopen_output.rs): fenced retry + commit + ACK.
    let (mut parent3, mut paused) = fixture(&store, "sbx_retained_reopen").await;
    let at = layer2_core::now_rfc3339();
    let reopen_native = paused.conversation.conversation_id.clone().unwrap();
    let archive = b"reopen retained archive".to_vec();
    let conversation = SandboxCheckpointConversation::new(
        paused.id.clone(),
        reopen_native.clone(),
        ConversationSnapshot {
            conversation_id: reopen_native.clone(),
            archive_sha256: format!("{:x}", Sha256::digest(&archive)),
            archive,
        },
    )
    .unwrap();
    let sealed = SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch: 1,
            object_reference: "checkpoint/retained-reopen".into(),
            sha256: "e".repeat(64),
            writers: WriterState::Resumed,
        },
        &[conversation],
        &at,
    )
    .unwrap();
    parent3.lifecycle.checkpoints.publish(sealed).unwrap();
    let identity =
        SandboxRotationIdentity::capture(&parent3, std::slice::from_ref(&paused)).unwrap();
    parent3
        .begin_image_rotation("image-v2".into(), identity, at.clone())
        .unwrap();
    let Some(SandboxLifecycleOperation::ImageRotation {
        phase,
        checkpoint_epoch,
        ..
    }) = parent3.lifecycle.operation.as_mut()
    else {
        unreachable!()
    };
    *phase = SandboxImageRotationPhase::ConversationReopen;
    *checkpoint_epoch = Some(1);
    parent3.runtime.as_mut().unwrap().provision_generation = Some(2);
    parent3.runtime.as_mut().unwrap().runtime_version = "image-v2".into();
    parent3.lifecycle.runtime_generation_high_water = 2;
    parent3
        .work
        .claim(
            "reopen-worker".into(),
            &at,
            layer2_core::rfc3339_at(std::time::SystemTime::now() + Duration::from_secs(300)),
        )
        .unwrap();
    parent3.validate().unwrap();
    paused.status = AgentStatus::Paused;
    store
        .sandboxes
        .update_one(
            doc! { "_id": parent3.id.as_str() },
            doc! { "$set": crate::store::sandboxes::sandbox_replacement_fields(&parent3).unwrap() },
        )
        .await
        .unwrap();
    store
        .agents
        .update_one(
            doc! { "_id": paused.id.as_str() },
            doc! { "$set": crate::store::agents::agent_replacement_fields(&paused).unwrap() },
        )
        .await
        .unwrap();
    let guard = AgentReopenGuard {
        owner_restart: None,
        sandbox: SandboxMutationGuard::capture(&parent3),
        agent_fence: paused.work.next_fence,
        native_conversation_id: reopen_native.clone(),
        runtime_generation: 2,
    };
    let reopen_stream = uuid::Uuid::new_v4().to_string();
    let reopen_recorder =
        TransientOnceRecorder::new(DurableAgentUpdateRecorder::new(store.clone()), 1);
    let (reopen_tx, mut reopen_rx) = mpsc::channel(4);
    let (reopen_ack_tx, mut reopen_ack_rx) = mpsc::channel(4);
    reopen_tx
        .send(admitted_frame(
            &policy,
            &reopen_stream,
            &reopen_native,
            1,
            reopen_ack_tx,
            None,
        ))
        .await
        .unwrap();
    let (finish_reopen, reopen_finished) = tokio::sync::oneshot::channel();
    let reopen_waiter = tokio::spawn(async move {
        let acked = tokio::time::timeout(Duration::from_secs(10), reopen_ack_rx.recv())
            .await
            .expect("reopen output ACKed after retry")
            .unwrap();
        assert_eq!(acked.cursor, 1);
        finish_reopen.send(()).unwrap();
    });
    drain_reopen_output(
        async {
            reopen_finished.await.unwrap();
            Ok(())
        },
        &mut reopen_rx,
        reopen_recorder.as_ref(),
        &paused.id,
        &guard,
        false,
    )
    .await
    .unwrap();
    reopen_waiter.await.unwrap();
    assert!(reopen_recorder.failed_once.load(Ordering::SeqCst));
    let reopen_cp = store
        .agent_message_checkpoint(&paused.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reopen_cp.version, 1);
    assert_eq!(reopen_cp.runtime_generation, 2);
    assert_eq!(reopen_cp.output.unwrap().cursor, 1);

    client.database(&name).drop().await.unwrap();
}

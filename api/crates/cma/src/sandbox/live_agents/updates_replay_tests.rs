use super::*;
use layer2_core::agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION};
use layer2_core::sandbox::AgentUpdateOutcome;
use layer3_adapter::{RuntimeOutputReceipt, RuntimeOutputSource};
use std::sync::Mutex;
use tokio::sync::Notify;

const AGENT: &str = "agt_retained_replay";
const CONVERSATION: &str = "retained-replay";
const GENERATION: u64 = 7;

#[derive(Default)]
struct ReplayRecorder {
    writer: Option<Arc<tokio::sync::Mutex<()>>>,
    entered: Notify,
    committed: Mutex<Vec<u64>>,
}

#[async_trait::async_trait]
impl AgentUpdateRecorder for ReplayRecorder {
    async fn record_update(
        &self,
        id: &AgentId,
        generation: u64,
        _assembly: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        _at: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        assert_eq!(id.as_str(), AGENT);
        assert_eq!(generation, GENERATION);
        let receipt = update.delivery_receipt().expect("reliable retained output");
        assert_eq!(receipt.source.native_conversation_id, CONVERSATION);
        self.entered.notify_one();
        let _writer = match &self.writer {
            Some(writer) => Some(writer.lock().await),
            None => None,
        };
        self.committed.lock().unwrap().push(receipt.source.cursor);
        Ok(AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        })
    }
}

fn start_recording(
    recorder: Arc<ReplayRecorder>,
    capacity: usize,
) -> (mpsc::Sender<ConversationUpdate>, oneshot::Receiver<()>) {
    let (send, receive) = mpsc::channel(capacity);
    let (activate, activated) = oneshot::channel();
    let (_, stopped) = spawn_observed(Weak::new(), activated, receive, recorder);
    assert!(activate
        .send(LiveAgentAttachmentIdentity {
            agent_id: AgentId(AGENT.into()),
            conversation_id: CONVERSATION.into(),
            runtime_generation: GENERATION,
            authority_fence: 2,
            nonce: 1,
        })
        .is_ok());
    (send, stopped)
}

fn owner_epoch(epoch: u64) -> Arc<Authority> {
    Authority::new(
        OwnershipToken {
            agent_id: AgentId(AGENT.into()),
            instance_id: format!("receiver-{epoch}"),
            epoch,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + Duration::from_secs(30),
    )
}

#[tokio::test]
async fn idle_recorder_allows_handoff_only_after_the_durable_write() {
    use tokio::time::timeout;

    let owner = owner_epoch(1);
    let writer = Arc::new(tokio::sync::Mutex::new(()));
    let locked = writer.lock().await;
    let recorder = Arc::new(ReplayRecorder {
        writer: Some(writer.clone()),
        ..Default::default()
    });
    let (send, stopped) = owner
        .run(async { start_recording(recorder.clone(), 1) })
        .await
        .unwrap();
    let (ack, mut received) = mpsc::channel(1);
    send.send(output(1, ack.clone())).await.unwrap();
    timeout(Duration::from_secs(2), recorder.entered.notified())
        .await
        .unwrap();
    assert!(
        owner.has_active_work(),
        "a pending journal write must block transfer"
    );
    assert!(received.try_recv().is_err());
    drop(locked);
    assert_eq!(
        timeout(Duration::from_secs(2), received.recv())
            .await
            .unwrap()
            .unwrap()
            .cursor,
        1
    );
    assert!(!send.is_closed());
    assert!(
        !owner.has_active_work(),
        "waiting for another update must permit handoff"
    );
    owner
        .run(async { assert!(owner.has_active_work()) })
        .await
        .unwrap();
    owner.revoke();
    let _ = timeout(Duration::from_secs(2), stopped)
        .await
        .expect("revocation must close the idle recorder");
    assert!(send.send(output(2, ack)).await.is_err());
    assert!(received.try_recv().is_err());
    assert_eq!(*recorder.committed.lock().unwrap(), [1]);
}

#[tokio::test]
async fn recorder_holds_authority_until_the_commit_ack_is_sent() {
    let owner = owner_epoch(1);
    let recorder = Arc::new(ReplayRecorder::default());
    let (send, stopped) = owner
        .run(async { start_recording(recorder.clone(), 1) })
        .await
        .unwrap();
    let (ack, mut received) = mpsc::channel(1);
    tokio::time::timeout(Duration::from_secs(2), async {
        send.send(output(1, ack.clone())).await.unwrap();
        recorder.entered.notified().await;
        send.send(output(2, ack)).await.unwrap();
        recorder.entered.notified().await;
        assert_eq!(*recorder.committed.lock().unwrap(), [1, 2]);
        assert!(
            owner.has_active_work(),
            "second ACK has no channel capacity"
        );
        assert_eq!(received.recv().await.unwrap().cursor, 1);
        assert_eq!(received.recv().await.unwrap().cursor, 2);
        assert!(!owner.has_active_work());
        drop(send);
        let _ = stopped.await;
    })
    .await
    .expect("a blocked ACK must resume when the receiver drains");
}

#[tokio::test]
async fn revoked_recorder_leaves_uncommitted_output_for_the_next_epoch() {
    let original = owner_epoch(1);
    let writer = Arc::new(tokio::sync::Mutex::new(()));
    let locked = writer.lock().await;
    let recorder = Arc::new(ReplayRecorder {
        writer: Some(writer.clone()),
        ..Default::default()
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        let (send, stopped) = original
            .run(async { start_recording(recorder.clone(), 1) })
            .await
            .unwrap();
        let (ack, mut received) = mpsc::channel(1);
        send.send(output(1, ack.clone())).await.unwrap();
        recorder.entered.notified().await;
        original
            .revoke_transports_after_local_drain()
            .await
            .unwrap();
        let _ = stopped.await;
        assert!(send.is_closed());
        assert!(recorder.committed.lock().unwrap().is_empty());
        assert!(received.try_recv().is_err());
        drop(locked);
        let successor = owner_epoch(2);
        let (send, stopped) = successor
            .run(async { start_recording(recorder.clone(), 1) })
            .await
            .unwrap();
        send.send(output(1, ack)).await.unwrap();
        assert_eq!(received.recv().await.unwrap().cursor, 1);
        drop(send);
        let _ = stopped.await;
        assert_eq!(*recorder.committed.lock().unwrap(), [1]);
    })
    .await
    .expect("revocation must unblock an admitted write and permit durable replay");
}

fn output(cursor: u64, ack: mpsc::Sender<RuntimeOutputSource>) -> ConversationUpdate {
    ConversationUpdate::RuntimeOutput {
        receipt: RuntimeOutputReceipt::new(
            RuntimeOutputSource {
                stream_id: "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
                cursor,
                native_conversation_id: CONVERSATION.into(),
                payload_sha256: format!("{cursor:064x}"),
            },
            ack,
        ),
        update: None,
    }
}

#[tokio::test]
async fn retained_replay_acknowledges_every_committed_cursor_beyond_buffer_capacity() {
    let recorder = Arc::new(ReplayRecorder::default());
    let (send, stopped) = start_recording(recorder.clone(), 256);
    let (ack, mut acknowledged) = mpsc::channel(1);
    tokio::time::timeout(Duration::from_secs(3), async {
        let producer = async {
            for cursor in 1..=1024 {
                send.send(output(cursor, ack.clone())).await.unwrap();
            }
            drop(send);
        };
        let consumer = async {
            for cursor in 1..=1024 {
                let receipt = acknowledged.recv().await.unwrap();
                assert_eq!(receipt.cursor, cursor);
                assert_eq!(
                    recorder.committed.lock().unwrap()[cursor as usize - 1],
                    cursor
                );
            }
        };
        tokio::join!(producer, consumer);
        let _ = stopped.await;
    })
    .await
    .expect("retained output and acknowledgements must make progress");
    assert_eq!(
        *recorder.committed.lock().unwrap(),
        (1..=1024).collect::<Vec<_>>()
    );
    assert!(acknowledged.try_recv().is_err());
}

fn retained_target() -> super::super::LiveAgentTarget {
    super::super::LiveAgentTarget {
        agent_id: AgentId(AGENT.into()),
        conversation_id: CONVERSATION.into(),
        runtime_generation: GENERATION,
    }
}

#[tokio::test]
async fn retained_open_drains_a_bounded_channel_before_the_native_reply() {
    let recorder = ReplayRecorder::default();
    let (updates, mut receive) = mpsc::channel(256);
    let (ack, mut acknowledged) = mpsc::channel(1);
    let mut stream = None;
    let target = retained_target();
    let open = async {
        let produce = async {
            for cursor in 1..=1024 {
                updates.send(output(cursor, ack.clone())).await.unwrap();
            }
        };
        let verify = async {
            for cursor in 1..=1024 {
                let source = acknowledged.recv().await.unwrap();
                assert_eq!(source.cursor, cursor);
                assert_eq!(
                    recorder.committed.lock().unwrap()[cursor as usize - 1],
                    cursor
                );
            }
        };
        tokio::join!(produce, verify);
        Ok(())
    };
    let drain = RetainedOutput {
        updates: &mut receive,
        stream: &mut stream,
    };
    tokio::time::timeout(
        Duration::from_secs(2),
        drain.while_opening(open, &recorder, &target),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(recorder.committed.lock().unwrap().len(), 1024);
    assert!(stream.is_some());
    assert!(receive.try_recv().is_err());
}

#[tokio::test]
async fn retained_open_refuses_unrelated_output_before_recording_or_ack() {
    for different_stream in [false, true] {
        let recorder = ReplayRecorder::default();
        let (updates, mut receive) = mpsc::channel(1);
        let (ack, mut acknowledged) = mpsc::channel(1);
        updates.send(output(1, ack)).await.unwrap();
        let mut target = retained_target();
        if !different_stream {
            target.conversation_id = "another-conversation".into();
        }
        let mut stream = different_stream.then(uuid::Uuid::new_v4);
        let drain = RetainedOutput {
            updates: &mut receive,
            stream: &mut stream,
        };
        let result = drain
            .while_opening(
                std::future::pending::<layer3_adapter::Result<()>>(),
                &recorder,
                &target,
            )
            .await;
        assert!(result.is_err());
        assert!(recorder.committed.lock().unwrap().is_empty());
        assert!(acknowledged.try_recv().is_err());
    }
}

#[tokio::test]
async fn retained_open_cancellation_does_not_ack_a_blocked_write() {
    let owner = owner_epoch(1);
    let writer = Arc::new(tokio::sync::Mutex::new(()));
    let _lock = writer.lock().await;
    let recorder = ReplayRecorder {
        writer: Some(writer.clone()),
        ..Default::default()
    };
    let (updates, mut receive) = mpsc::channel(1);
    let (ack, mut acknowledged) = mpsc::channel(1);
    updates.send(output(1, ack)).await.unwrap();
    let mut stream = None;
    let target = retained_target();
    let drain = RetainedOutput {
        updates: &mut receive,
        stream: &mut stream,
    };
    let open = owner.run(drain.while_opening(
        std::future::pending::<layer3_adapter::Result<()>>(),
        &recorder,
        &target,
    ));
    let revoke = async {
        recorder.entered.notified().await;
        owner.revoke();
    };
    let (outcome, ()) =
        tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(open, revoke) })
            .await
            .unwrap();
    assert!(outcome.is_err());
    assert!(recorder.committed.lock().unwrap().is_empty());
    assert!(acknowledged.try_recv().is_err());
}

#[tokio::test]
async fn retained_replay_leaves_the_writer_available_to_confirmation() {
    let writer = Arc::new(tokio::sync::Mutex::new(()));
    let recorder = Arc::new(ReplayRecorder {
        writer: Some(writer.clone()),
        ..ReplayRecorder::default()
    });
    let (send, stopped) = start_recording(recorder.clone(), 1);
    let (ack, mut acknowledged) = mpsc::channel(1);
    tokio::time::timeout(Duration::from_secs(2), async {
        let confirmation = writer.lock().await;
        send.send(output(1, ack)).await.unwrap();
        recorder.entered.notified().await;
        assert!(acknowledged.try_recv().is_err());
        assert!(recorder.committed.lock().unwrap().is_empty());
        drop(confirmation);
        assert_eq!(acknowledged.recv().await.unwrap().cursor, 1);
        drop(send);
        let _ = stopped.await;
    })
    .await
    .expect("native confirmation and the durable recorder must both make progress");
    assert_eq!(*recorder.committed.lock().unwrap(), [1]);
}

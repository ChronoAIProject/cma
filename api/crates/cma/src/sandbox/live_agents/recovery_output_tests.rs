use super::*;
use layer2_core::sandbox::{AgentConversationError, AgentMessageAssembly, AgentUpdateOutcome};
use layer3_adapter::{RuntimeOutputReceipt, RuntimeOutputSource};
use tokio::sync::Notify;

#[derive(Default)]
struct Recorder {
    entered: Notify,
    release: Notify,
}
#[async_trait::async_trait]
impl AgentUpdateRecorder for Recorder {
    async fn record_update(
        &self,
        _: &AgentId,
        _: u64,
        _: &mut AgentMessageAssembly,
        _: &ConversationUpdate,
        _: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        self.entered.notify_one();
        self.release.notified().await;
        Ok(AgentUpdateOutcome {
            appended: vec![],
            turn_closed: false,
        })
    }
}
fn target() -> LiveAgentTarget {
    LiveAgentTarget {
        agent_id: AgentId("agt_recovery".into()),
        conversation_id: "original".into(),
        runtime_generation: 7,
    }
}
fn input() -> ConversationInputSender {
    ConversationInputSender::spawn(1, |_| async { Ok(()) })
}
fn output() -> (ConversationUpdate, mpsc::Receiver<RuntimeOutputSource>) {
    let (send, received) = mpsc::channel(1);
    (
        ConversationUpdate::RuntimeOutput {
            receipt: RuntimeOutputReceipt::new(
                RuntimeOutputSource {
                    stream_id: "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
                    cursor: 1,
                    native_conversation_id: "original".into(),
                    payload_sha256: "a".repeat(64),
                },
                send,
            ),
            update: None,
        },
        received,
    )
}

fn stage(
    registry: &Arc<LiveAgentRegistry>,
    target: &LiveAgentTarget,
    fence: u64,
    updates: mpsc::Receiver<ConversationUpdate>,
    recorder: Arc<Recorder>,
) -> LiveAgentAttachment {
    registry
        .attach(
            target.agent_id.clone(),
            target.conversation_id.clone(),
            target.runtime_generation,
            fence,
            RuntimeCapabilities::default(),
            input(),
            updates,
            recorder,
        )
        .unwrap()
}

#[tokio::test]
async fn staged_attachment_buffers_output_until_published_recording_commits() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    let recorder = Arc::new(Recorder::default());
    let (send, received) = mpsc::channel(1);
    let attachment = stage(&registry, &target, 9, received, recorder.clone());
    let (update, mut ack) = output();
    send.send(update).await.unwrap();
    assert!(!registry.target_is_attached(&target));
    assert!(ack.try_recv().is_err());

    registry.publish_and_activate(&attachment).unwrap();
    assert!(registry.target_is_attached(&target));
    recorder.entered.notified().await;
    assert!(ack.try_recv().is_err());
    recorder.release.notify_one();
    assert_eq!(ack.recv().await.unwrap().cursor, 1);
    registry.fence(&target.agent_id, Some(7), 9);
}

#[tokio::test]
async fn cancelled_or_superseded_recovery_never_acks_or_removes_the_replacement() {
    for replace in [false, true] {
        let registry = Arc::new(LiveAgentRegistry::default());
        let target = target();
        let recorder = Arc::new(Recorder::default());
        let (send, received) = mpsc::channel(1);
        let attachment = stage(&registry, &target, 9, received, recorder.clone());
        let (update, mut ack) = output();
        send.send(update).await.unwrap();
        if replace {
            registry.publish_and_activate(&attachment).unwrap();
            recorder.entered.notified().await;
            let (_send, received) = mpsc::channel(1);
            let successor = stage(&registry, &target, 10, received, recorder.clone());
            registry.publish_and_activate(&successor).unwrap();
            registry.rollback(&attachment);
            assert_eq!(
                registry.published_attachment(&target).unwrap().identity(),
                successor.identity()
            );
            registry.fence(&target.agent_id, Some(7), 10);
        } else {
            assert!(!registry.target_is_attached(&target));
            registry.rollback(&attachment);
        }
        send.closed().await;
        recorder.release.notify_one();
        assert!(ack.recv().await.is_none());
    }
}

#[tokio::test]
async fn stopped_recorder_cannot_publish_its_staged_attachment() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    let (send, received) = mpsc::channel(1);
    let attachment = stage(
        &registry,
        &target,
        9,
        received,
        Arc::new(Recorder::default()),
    );
    registry.lock().staged[&target.agent_id].task.abort();
    send.closed().await;
    assert_eq!(
        registry.publish_and_activate(&attachment),
        Err(LiveAgentRegistryError::NotAttached)
    );
    assert!(!registry.target_is_attached(&target));
}

#[tokio::test]
async fn fenced_handoff_cannot_publish_or_ack_its_buffered_output() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    let recorder = Arc::new(Recorder::default());
    let (send, received) = mpsc::channel(1);
    let attachment = stage(&registry, &target, 9, received, recorder.clone());
    let (update, mut ack) = output();
    send.send(update).await.unwrap();
    registry.fence(&target.agent_id, Some(7), 9);
    assert!(registry.publish_and_activate(&attachment).is_err());
    send.closed().await;
    recorder.release.notify_one();
    assert!(ack.recv().await.is_none());
    assert!(!registry.target_is_attached(&target));
}

#[tokio::test]
async fn manager_revocation_cancels_the_current_output_owner() {
    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };
    use layer3_adapter::owner_protocol::TransportAuthority;
    let registry = Arc::new(LiveAgentRegistry::default());
    let coordinator = OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::default()),
        Member {
            instance_id: "recovery-owner".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    registry.install_ownership(coordinator.clone());
    let target = target();
    let authority = coordinator
        .acquire(&target.agent_id)
        .await
        .unwrap()
        .unwrap();
    let recorder = Arc::new(Recorder::default());
    let (send, received) = mpsc::channel(1);
    let attachment = authority
        .run(async { stage(&registry, &target, 9, received, recorder.clone()) })
        .await
        .unwrap();
    registry.publish_and_activate(&attachment).unwrap();
    let (update, mut ack) = output();
    send.send(update).await.unwrap();
    recorder.entered.notified().await;
    TransportAuthority::revoke(authority.as_ref());
    send.closed().await;
    recorder.release.notify_one();
    assert!(ack.recv().await.is_none());
    assert!(!registry.target_is_attached(&target));
    assert!(registry.publish_and_activate(&attachment).is_err());
}

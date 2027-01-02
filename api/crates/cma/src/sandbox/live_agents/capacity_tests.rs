use super::super::*;
use layer2_core::{
    sandbox::{AgentConversationError, AgentMessageAssembly, AgentUpdateOutcome},
    RuntimeCapability,
};

struct Recorder;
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
        Ok(AgentUpdateOutcome {
            appended: vec![],
            turn_closed: false,
        })
    }
}

fn staged(
    registry: &Arc<LiveAgentRegistry>,
    target: &LiveAgentTarget,
    fence: u64,
) -> (LiveAgentAttachment, mpsc::Sender<ConversationUpdate>) {
    let input = ConversationInputSender::spawn(4, |_| async { Ok(()) });
    let (sender, updates) = mpsc::channel(4);
    let attachment = registry
        .attach(
            target.agent_id.clone(),
            target.conversation_id.clone(),
            target.runtime_generation,
            fence,
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            input,
            updates,
            Arc::new(Recorder),
        )
        .unwrap();
    (attachment, sender)
}
fn target() -> LiveAgentTarget {
    LiveAgentTarget {
        agent_id: AgentId::generate(),
        conversation_id: "retained-conversation".into(),
        runtime_generation: 3,
    }
}

#[tokio::test]
async fn only_exact_live_published_attachment_is_observed_without_promoting_staged_state() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    assert!(!registry.recovery_attachment_is_active(&target, 7));
    let (first, _updates) = staged(&registry, &target, 7);
    assert!(!registry.recovery_attachment_is_active(&target, 7));
    registry.publish_and_activate(&first).unwrap();
    assert!(registry.recovery_attachment_is_active(&target, 7));
    for fence in [0, 6, 8] {
        assert!(!registry.recovery_attachment_is_active(&target, fence));
        assert!(registry.recovery_attachment_is_active(&target, 7));
    }
    for different in [
        LiveAgentTarget {
            agent_id: AgentId::generate(),
            ..target.clone()
        },
        LiveAgentTarget {
            conversation_id: "other-conversation".into(),
            ..target.clone()
        },
        LiveAgentTarget {
            runtime_generation: 0,
            ..target.clone()
        },
        LiveAgentTarget {
            runtime_generation: 2,
            ..target.clone()
        },
        LiveAgentTarget {
            runtime_generation: 4,
            ..target.clone()
        },
    ] {
        assert!(!registry.recovery_attachment_is_active(&different, 7));
    }
    let (next, _next_updates) = staged(&registry, &target, 8);
    // A staged successor advances the watermark but this observation cannot
    // publish it or reinterpret the previous connection under its new fence.
    for fence in [7, 8] {
        assert!(!registry.recovery_attachment_is_active(&target, fence));
    }
    registry.publish_and_activate(&next).unwrap();
    assert!(registry.recovery_attachment_is_active(&target, 8));
    registry.fence(&target.agent_id, Some(3), 8);
    assert!(!registry.recovery_attachment_is_active(&target, 8));
}

#[tokio::test]
async fn a_fenced_watermark_refuses_even_if_the_entry_is_still_present() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    let (attached, _updates) = staged(&registry, &target, 7);
    registry.publish_and_activate(&attached).unwrap();
    {
        let mut state = registry.lock();
        state.watermarks.get_mut(&target.agent_id).unwrap().fenced = true;
    }
    assert!(!registry.recovery_attachment_is_active(&target, 7));
}

#[tokio::test]
async fn ended_task_and_lost_attachment_cannot_report_already_active() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    let (attached, sender) = staged(&registry, &target, 7);
    registry.publish_and_activate(&attached).unwrap();
    let task = registry
        .lock()
        .entries
        .get(&target.agent_id)
        .unwrap()
        .task
        .clone();
    task.abort();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!registry.recovery_attachment_is_active(&target, 7));
    drop(sender);
    registry.lock().entries.remove(&target.agent_id);
    assert!(!registry.recovery_attachment_is_active(&target, 7));
    // A new process's empty registry cannot establish native confirmation.
    assert!(!LiveAgentRegistry::default().recovery_attachment_is_active(&target, 7));
}

#[tokio::test]
async fn closed_input_is_not_usable_while_the_recorder_lives() {
    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };
    use layer3_adapter::{AdapterError, ConversationInput};

    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    let coordinator = OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::default()),
        Member {
            instance_id: "input-fixture".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://input.fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 4,
        },
    )
    .await
    .unwrap();
    registry.install_ownership(coordinator.clone());
    let owner = coordinator
        .acquire(&target.agent_id)
        .await
        .unwrap()
        .unwrap();
    let writer = ConversationInputSender::spawn(1, |_| async {
        Err(AdapterError::Unavailable("fixture write failed".into()))
    });
    let (output, updates) = mpsc::channel(1);
    let attachment = owner
        .run(async {
            registry
                .attach(
                    target.agent_id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    7,
                    RuntimeCapabilities::new([RuntimeCapability::Conversation]),
                    writer.clone(),
                    updates,
                    Arc::new(Recorder),
                )
                .unwrap()
        })
        .await
        .unwrap();
    registry.publish_and_activate(&attachment).unwrap();
    assert!(registry.resolve_target(&target, Some(&owner.token)).is_ok());
    assert!(registry.owned_input_is_usable(&target, &owner.token));
    let other_agent = AgentId::generate();
    let other_owner = coordinator.acquire(&other_agent).await.unwrap().unwrap();
    let cross_scope = other_owner
        .run(AgentRuntimeRegistry::resolve(registry.as_ref(), &target))
        .await
        .unwrap()
        .unwrap();
    assert!(cross_scope.input.same_channel(&writer));

    let retained = registry
        .lock()
        .entries
        .get_mut(&target.agent_id)
        .unwrap()
        .manager_authority
        .replace(other_owner.clone());
    let scoped = owner
        .run(AgentRuntimeRegistry::resolve(registry.as_ref(), &target))
        .await
        .unwrap();
    assert!(matches!(scoped, Err(AgentRuntimeError::StaleGeneration)));
    registry
        .lock()
        .entries
        .get_mut(&target.agent_id)
        .unwrap()
        .manager_authority = retained;

    assert!(matches!(
        registry.retained_input_action(&target, &owner.token, 7, None, Some(1), None),
        RetainedInputAction::Reuse
    ));
    let mut foreign = owner.token.clone();
    foreign.epoch += 1;
    assert!(matches!(
        registry.resolve_target(&target, Some(&foreign)),
        Err(AgentRuntimeError::StaleGeneration)
    ));
    assert!(!registry.owned_input_is_usable(&target, &foreign));

    assert!(writer.send(ConversationInput::Cancel).await.is_err());
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while !writer.is_closed() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!output.is_closed());
    assert!(registry.owned_target_is_recording(&target, &owner.token));
    assert!(matches!(
        registry.resolve_target(&target, Some(&owner.token)),
        Err(AgentRuntimeError::NotFound)
    ));
    assert!(!registry.owned_input_is_usable(&target, &owner.token));
    assert!(!registry.recovery_attachment_is_active(&target, 7));
    let closed = registry.closed_input_recorder(&target, &owner.token);
    assert_eq!(closed, Some(attachment.nonce));
    assert!(matches!(
        registry.retained_input_action(&target, &owner.token, 7, None, None, None),
        RetainedInputAction::KeepRecording
    ));
    assert!(matches!(
        registry.retained_input_action(&target, &owner.token, 7, closed, Some(1), None),
        RetainedInputAction::KeepRecording
    ));
    assert!(matches!(
        registry.retained_input_action(&target, &owner.token, 7, closed, None, None),
        RetainedInputAction::Replace
    ));

    assert!(matches!(
        registry.capacity_input_action(&target, 7, Some(1), None),
        RetainedInputAction::KeepRecording
    ));
    assert!(matches!(
        registry.capacity_input_action(&target, 7, None, None),
        RetainedInputAction::Replace
    ));
    assert!(matches!(
        registry.capacity_input_action(&target, 9, Some(1), None),
        RetainedInputAction::Replace
    ));
    assert!(matches!(
        registry.capacity_input_action(&target, 6, Some(1), None),
        RetainedInputAction::KeepRecording
    ));
    {
        let mut state = registry.lock();
        state
            .watermarks
            .get_mut(&target.agent_id)
            .unwrap()
            .authority_fence = 10;
    }
    assert!(matches!(
        registry.capacity_input_action(&target, 9, Some(1), Some(1)),
        RetainedInputAction::KeepRecording
    ));
    {
        let mut state = registry.lock();
        state
            .watermarks
            .get_mut(&target.agent_id)
            .unwrap()
            .authority_fence = 7;
    }
    let (replacement_output, updates) = mpsc::channel(1);
    let replacement = owner
        .run(async {
            registry
                .attach(
                    target.agent_id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    7,
                    RuntimeCapabilities::new([RuntimeCapability::Conversation]),
                    ConversationInputSender::spawn(1, |_| async { Ok(()) }),
                    updates,
                    Arc::new(Recorder),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_ne!(replacement.nonce, attachment.nonce);
    registry.publish_and_activate(&replacement).unwrap();
    registry.connection_ended(attachment.identity()).await;
    assert!(!replacement_output.is_closed());
    let rebound = registry
        .resolve_target(&target, Some(&owner.token))
        .unwrap();
    rebound.input.send(ConversationInput::Cancel).await.unwrap();
}

#[tokio::test]
async fn published_attachment_binds_the_exact_conversation_and_generation() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    let (attached, _updates) = staged(&registry, &target, 17);
    assert!(!registry.has_published_entry(&target.agent_id));
    assert!(registry.published_attachment(&target).is_none());
    registry.publish_and_activate(&attached).unwrap();
    assert!(registry.has_published_entry(&target.agent_id));
    assert_eq!(
        registry.published_attachment(&target).unwrap().identity(),
        attached.identity()
    );
    for different in [
        LiveAgentTarget {
            conversation_id: "changed".into(),
            ..target.clone()
        },
        LiveAgentTarget {
            runtime_generation: 8,
            ..target.clone()
        },
        LiveAgentTarget {
            agent_id: AgentId::generate(),
            ..target.clone()
        },
    ] {
        assert!(registry.published_attachment(&different).is_none());
    }
}

#[tokio::test]
async fn observing_registry_input_keeps_original_status_and_nonce() {
    let registry = Arc::new(LiveAgentRegistry::default());
    let target = target();
    let (status, nonce) = registry.observe_input(&target, None, None);
    assert!(matches!(status, InputStatus::Missing));
    assert_eq!(nonce, None);
    let (original, _updates) = staged(&registry, &target, 7);
    let (status, nonce) = registry.observe_input(&target, None, None);
    assert!(matches!(status, InputStatus::Unpublished));
    assert_eq!(nonce, None);
    registry.publish_and_activate(&original).unwrap();

    let (status, nonce) = registry.observe_input(&target, None, Some(7));
    assert!(matches!(status, InputStatus::Usable));
    assert_eq!(nonce, Some(original.nonce));
    let stale = LiveAgentTarget { runtime_generation: target.runtime_generation + 1, ..target.clone() };
    let (status, nonce) = registry.observe_input(&stale, None, Some(7));
    assert!(matches!(status, InputStatus::WrongGeneration));
    assert_eq!(nonce, Some(original.nonce));
    assert!(matches!(registry.resolve_target(&stale, None), Err(AgentRuntimeError::StaleGeneration)));
}

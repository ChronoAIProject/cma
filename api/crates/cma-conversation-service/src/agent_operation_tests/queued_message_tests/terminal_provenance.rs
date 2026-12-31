use super::*;
use layer2_core::sandbox::{AgentLogKind, AgentOperationIntent};

#[tokio::test]
async fn identified_direct_terminal_preserves_same_second_delivered_queue_item() {
    let store = Arc::new(InMemorySandboxStore::default());
    let (sandbox, agent) = seed_transition(&store, MajorOpKind::ReviveSandbox).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry);
    let sequence = queue(&service, &agent, "same payload").await;
    let sandbox = publish_active(&store, sandbox).await;
    let queued = service
        .dispatch_lifecycle_queued_message(&sandbox, &agent.id, sequence, LATER.into())
        .await
        .unwrap();
    let generation = queued.agent.conversation.runtime_generation.unwrap();
    let recorder = DurableAgentUpdateRecorder::new(store.clone());
    let mut assembly = AgentMessageAssembly::default();
    recorder
        .record_update(
            &agent.id,
            generation,
            &mut assembly,
            &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
            LATEST.into(),
        )
        .await
        .unwrap();
    let completed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(completed.status, AgentStatus::Ready);
    assert_eq!(completed.conversation.queued_messages.len(), 1);
    assert_eq!(
        completed.conversation.queued_messages[0].state,
        QueuedMessageState::Delivered
    );

    let AgentMessageOutcome::Dispatched(direct) = service
        .send_message(&owner(), &agent.id, "same payload".into())
        .await
        .unwrap()
    else {
        panic!("ready agent must dispatch directly");
    };
    assert_ne!(direct.turn_sequence, queued.turn_sequence);
    let started = store
        .agent_log_entry(&agent.id, direct.turn_sequence)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        started.kind,
        AgentLogKind::TurnStarted { turn_sequence, origin_key: None, .. }
            if turn_sequence == direct.turn_sequence
    ));
    let mut current = store.get_agent(&agent.id).await.unwrap().unwrap();
    let operation = current.conversation.operation.as_ref().unwrap();
    let AgentOperationIntent::SendMessage { payload_sha256 } = &operation.intent else {
        panic!("direct send must retain its payload digest");
    };
    assert_eq!(started.appended_at, operation.dispatch_fenced_at);
    assert_eq!(
        current.conversation.queued_messages[0].payload_sha256,
        *payload_sha256
    );
    // Model the historical queue row and direct dispatch sharing one wall-clock
    // second deterministically, independent of the test runner's clock.
    let entry = &mut current.conversation.queued_messages[0];
    entry.dispatch_fenced_at = Some(operation.dispatch_fenced_at.clone());
    let retained = entry.clone();
    assert_eq!(retained.sequence, sequence);
    let revision = current.revision;
    current.revision += 1;
    store.save_agent(revision, current.clone()).await.unwrap();

    let prompt_id = layer3_adapter::PromptIdentity::new(
        current.conversation.conversation_id.as_deref().unwrap(),
        generation,
        direct.turn_sequence,
    );
    recorder
        .record_update(
            &agent.id,
            generation,
            &mut assembly,
            &ConversationUpdate::TurnEndedForPrompt {
                prompt_id,
                response: PromptResponse::new(TurnStopReason::EndTurn),
            },
            started.appended_at,
        )
        .await
        .unwrap();
    let observed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(observed.status, AgentStatus::Ready);
    assert_eq!(observed.conversation.queued_messages, vec![retained]);
    assert_eq!(
        observed.conversation.operation.unwrap().state,
        AgentOperationDelivery::ExecutionObserved
    );
    assert!(matches!(inputs.lock().unwrap().as_slice(),
        [ConversationInput::RecoverablePrompt { content: first, .. }, ConversationInput::RecoverablePrompt { content: second, .. }]
            if prompt_text(first) == "same payload" && prompt_text(second) == "same payload"
    ));
}

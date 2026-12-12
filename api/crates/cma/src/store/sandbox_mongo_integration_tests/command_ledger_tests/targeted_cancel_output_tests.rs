use super::*;
use layer2_core::sandbox::agent_io::{
    CommandAdmissionError, TargetedControlError, TargetedControlInspection,
};
use layer3_adapter::MessageId;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_append_bridges_same_turn_output_without_retargeting_or_double_admission() {
    use super::super::super::work_tests::live_request;
    let (client, name) = database("retained_append").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let (store, agent) =
        super::super::super::execution_tests::prepare_log_fixture(store, agent, 6).await;
    let (store, agent, mut cancel, source) = compose_active(store, agent, parent.clone()).await;
    let store = Arc::new(store);
    let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
        store.clone(),
        Arc::default(),
        None,
        false,
        false,
        None,
        true,
    );
    let mut assembly = AgentMessageAssembly::default();
    append(&recorder, &agent, &mut assembly, "first").await;
    let observed = store.get_agent(&agent.id).await.unwrap().unwrap();
    cancel.command.expected_agent_revision = observed.revision;
    cancel.observed_agent_revision = observed.revision;
    let interrupted = store.reserve_targeted_control(cancel).await.unwrap();
    let mut request = live_request(&observed, &parent, "followup");
    request.queue_capacity = 8;
    for _ in 0..3 {
        append(&recorder, &agent, &mut assembly, "first").await;
    }
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(current.revision, observed.revision + 3);
    let before = snapshot(&store).await;
    assert_eq!(
        store.reserve_command(request.clone()).await.unwrap_err(),
        CommandLedgerError::KnownAborted
    );
    let mut changed_parent = request.clone();
    changed_parent.parent.expected_revision += 1;
    let mut changed_policy = request.clone();
    changed_policy.policy.policy_revision += 1;
    for stale in [changed_parent, changed_policy] {
        assert_eq!(
            store
                .reserve_retained_append(stale, &observed)
                .await
                .unwrap_err(),
            CommandLedgerError::KnownAborted
        );
    }
    let mut stale = observed.clone();
    stale.conversation.runtime_generation = Some(9);
    assert_eq!(
        store
            .reserve_retained_append(request.clone(), &stale)
            .await
            .unwrap_err(),
        CommandLedgerError::KnownAborted
    );
    assert_eq!(snapshot(&store).await, before);
    let CommandReservationResult::Created(created) = store
        .reserve_retained_append(request.clone(), &observed)
        .await
        .unwrap()
    else {
        panic!("fresh append must create a receipt")
    };
    assert_eq!(created.receipt.response_id, request.response_id);
    assert_eq!(created.receipt.envelope, request.envelope);
    assert_ne!(created.receipt.response_id, source.receipt.response_id);
    assert!(created.receipt.agent_order > interrupted.record.receipt.agent_order);
    let after = snapshot(&store).await;
    assert_eq!(after[2].len(), before[2].len() + 1);
    assert_eq!(
        store
            .reserve_retained_append(request, &observed)
            .await
            .unwrap(),
        CommandReservationResult::Existing(created)
    );
    assert_eq!(snapshot(&store).await, after);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interruption_pair_recovery_bridges_only_observed_output_and_never_reopens_admission() {
    let (client, name) = database("interruption_output").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let (store, agent) =
        super::super::super::execution_tests::prepare_log_fixture(store, agent, 6).await;
    let (store, agent, mut request, source) = compose_active(store, agent, parent).await;
    let store = Arc::new(store);
    let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
        store.clone(),
        Arc::default(),
        None,
        false,
        false,
        None,
        true,
    );
    let mut assembly = AgentMessageAssembly::default();
    append(&recorder, &agent, &mut assembly, "first").await;
    let original = store.get_agent(&agent.id).await.unwrap().unwrap();
    request.command.expected_agent_revision = original.revision;
    request.observed_agent_revision = original.revision;
    let mut intent = super::super::interrupting_message::pair(request);
    let accepted = store
        .reserve_interrupting_message(intent.clone())
        .await
        .unwrap();
    for _ in 0..12 {
        append(&recorder, &agent, &mut assembly, "first").await;
    }
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(current.revision, original.revision + 12);
    intent.control.observed_agent_revision = current.revision;
    let mut stale = intent.control.clone();
    stale.command.key_sha256 = command_key_digest("different-interrupt").unwrap();
    stale.command.envelope.command_id = AgentCommandId::generate();
    append(&recorder, &agent, &mut assembly, "first").await;
    let before = snapshot(&store).await;
    assert_eq!(
        store.inspect_targeted_control(stale.clone()).await.unwrap(),
        TargetedControlInspection::NotAdmitted
    );
    assert_eq!(
        store
            .reserve_interrupting_message(super::super::interrupting_message::pair(stale.clone()))
            .await
            .unwrap_err(),
        CommandLedgerError::Conflict
    );
    assert_eq!(
        store
            .inspect_targeted_control(intent.control.clone())
            .await
            .unwrap(),
        TargetedControlInspection::Existing(Box::new(accepted.control.clone()))
    );
    append(&recorder, &agent, &mut assembly, "first").await;
    assert_eq!(
        store
            .reserve_interrupting_message(intent.clone())
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(&snapshot(&store).await[2..], &before[2..]);
    // A flush between text runs breaks the proof, even on this same turn.
    append(&recorder, &agent, &mut assembly, "second").await;
    append(&recorder, &agent, &mut assembly, "second").await;
    assert_eq!(
        store.inspect_targeted_control(stale).await.unwrap_err(),
        CommandLedgerError::Conflict
    );
    let next = finish_and_start(&store, &agent, &source).await;
    assert_ne!(
        next.conversation.active_turn,
        Some(intent.control.target.turn_sequence)
    );
    assert_eq!(
        store
            .reserve_interrupting_message(intent.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::Conflict
    );
    intent.control.observed_agent_revision = next.revision;
    assert_eq!(
        store.reserve_interrupting_message(intent).await.unwrap(),
        accepted
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_cancel_bridges_only_consecutive_same_turn_text_commits() {
    for segmented in [false, true] {
        cancel_during_output(segmented).await;
    }
}

async fn cancel_during_output(segmented: bool) {
    let (client, name) = database("targeted_cancel_output").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let (store, agent) =
        super::super::super::execution_tests::prepare_log_fixture(store, agent, 6).await;
    let (store, agent, mut request, source) = compose_active(store, agent, parent).await;
    if segmented {
        super::super::super::execution_tests::adopt_log_fixture(
            &store,
            &agent,
            AgentLogKind::ModeChanged {
                mode: "fixture".into(),
            },
        )
        .await;
    }
    let store = Arc::new(store);
    let (service, context) = public_service(&store, &agent).await;
    let recorder = DurableAgentUpdateRecorder::with_incremental_output_policy(
        store.clone(),
        Arc::default(),
        None,
        false,
        false,
        None,
        true,
    );
    let mut assembly = AgentMessageAssembly::default();
    // First-text and delivery metadata may change on the opening chunk.
    append(&recorder, &agent, &mut assembly, "first").await;
    let original = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        original.conversation.active_turn,
        Some(request.target.turn_sequence)
    );
    request.allow_cancel_output_advance = true;
    request.command.expected_agent_revision = original.revision;
    for _ in 0..12 {
        append(&recorder, &agent, &mut assembly, "first").await;
    }
    let observed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(observed.revision, original.revision + 12);
    request.observed_agent_revision = observed.revision;

    let admission_store = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        admission_store
            .inspect_targeted_control(request.clone())
            .await
            .unwrap(),
        TargetedControlInspection::MissingAfterOutputAdvance
    );
    append(&recorder, &agent, &mut assembly, "first").await;
    let boundary = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(boundary.revision, observed.revision + 1);
    let admitted = admission_store
        .reserve_targeted_control(request.clone())
        .await
        .unwrap();
    assert_eq!(admitted.binding.expected_agent_revision, original.revision);
    assert_eq!(admitted.binding.response_id, request.target.response_id);
    assert_eq!(
        admitted.binding.response_command_id,
        source.receipt.envelope.command_id
    );
    assert_eq!(admitted.binding.turn_sequence, request.target.turn_sequence);

    // The public service also authorizes the original revision after output.
    let submit = |submission| {
        service.admit_response_control(
            &context,
            "fixture",
            CommandSubmissionSource::Api,
            submission,
        )
    };
    let submission = TargetedControlSubmission {
        agent_id: agent.id.clone(),
        target: request.target.clone(),
        expected_agent_revision: original.revision,
        command: AgentCommand::Interrupt,
        idempotency_key: "cancel-during-output".into(),
    };
    let accepted = submit(submission.clone()).await.unwrap();
    assert_eq!(accepted.target, request.target);
    assert_eq!(accepted.expected_agent_revision, original.revision);

    // Inspect a distinct key, then flush the old message and publish the first
    // delta of a new message in the same commit, within the same active turn.
    request.command.key_sha256 = command_key_digest("cancel-across-mixed").unwrap();
    request.command.envelope.command_id = AgentCommandId::generate();
    request.observed_agent_revision = boundary.revision;
    assert_eq!(
        admission_store
            .inspect_targeted_control(request.clone())
            .await
            .unwrap(),
        TargetedControlInspection::MissingAfterOutputAdvance
    );
    append(&recorder, &agent, &mut assembly, "second").await;
    let mixed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(mixed.revision, boundary.revision + 1);
    assert_eq!(
        mixed.conversation.active_turn,
        boundary.conversation.active_turn
    );
    let rows = store
        .agent_log(&agent.id, boundary.conversation.last_seq, 8)
        .await
        .unwrap();
    assert!(matches!(
        rows.as_slice(),
        [
            AgentLogEntry {
                kind: AgentLogKind::AgentMessage { .. },
                ..
            },
            AgentLogEntry {
                kind: AgentLogKind::AgentMessageDelta { .. },
                ..
            },
        ]
    ));
    let before = snapshot(&store).await;
    assert_eq!(
        admission_store
            .reserve_targeted_control(request.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::Conflict
    );

    // Later text begins a fresh interval at the mixed revision.
    append(&recorder, &agent, &mut assembly, "second").await;
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    request.observed_agent_revision = current.revision;
    assert_eq!(
        admission_store
            .inspect_targeted_control(request.clone())
            .await
            .unwrap(),
        TargetedControlInspection::NotAdmitted
    );
    let mut at_mixed = request.clone();
    at_mixed.command.expected_agent_revision = mixed.revision;
    assert_eq!(
        admission_store
            .inspect_targeted_control(at_mixed)
            .await
            .unwrap(),
        TargetedControlInspection::MissingAfterOutputAdvance
    );
    assert_eq!(&snapshot(&store).await[2..], &before[2..]);

    let next = finish_and_start(&store, &agent, &source).await;
    assert_ne!(
        next.conversation.active_turn,
        Some(request.target.turn_sequence)
    );
    let commands_after_turn = snapshot(&store).await;
    assert_eq!(
        admission_store
            .reserve_targeted_control(request.clone())
            .await
            .unwrap_err(),
        CommandLedgerError::Conflict
    );
    request.observed_agent_revision = next.revision;
    assert_eq!(
        admission_store
            .reserve_targeted_control(request)
            .await
            .unwrap_err(),
        CommandLedgerError::NotAdmissible
    );
    assert_eq!(submit(submission.clone()).await.unwrap(), accepted);
    let mut changed = submission;
    changed.expected_agent_revision += 1;
    assert!(matches!(
        submit(changed).await,
        Err(TargetedControlError::Admission(
            CommandAdmissionError::Ledger(CommandLedgerError::IdempotencyConflict)
        ))
    ));
    assert_eq!(&snapshot(&store).await[2..], &commands_after_turn[2..]);
    client.database(&name).drop().await.unwrap();
}

async fn append(
    recorder: &DurableAgentUpdateRecorder,
    agent: &Agent,
    assembly: &mut AgentMessageAssembly,
    message_id: &'static str,
) {
    recorder
        .record_update(
            &agent.id,
            agent.conversation.runtime_generation.unwrap(),
            assembly,
            &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::from("x")).message_id(MessageId::new(message_id)),
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
}

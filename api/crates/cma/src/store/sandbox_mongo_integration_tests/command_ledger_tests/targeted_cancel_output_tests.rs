use super::*;
use cma_conversation_service::agent_command_service::{
    CommandAdmissionError, TargetedControlError,
};
use layer2_core::sandbox::agent_io::TargetedControlInspection;
use layer3_adapter::MessageId;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn queued_withdrawal_fences_the_command_while_foreground_output_advances() {
    use super::super::super::work_tests::live_request;

    let (client, name) = database("queued_withdrawal_output").await;
    let (store, agent, parent) = fixture(&name, &client).await;
    let (store, agent) =
        super::super::super::execution_tests::prepare_log_fixture(store, agent, 6).await;
    let (store, agent, control, _) = compose_active(store, agent, parent.clone()).await;
    let queued = record(
        store
            .reserve_command(live_request(&agent, &parent, "queued"))
            .await
            .unwrap(),
    );
    let request = QueuedCancellationReservation {
        command: control.command,
        target: QueuedCancellationTarget {
            response_id: queued.receipt.response_id.clone().unwrap(),
            source_command_id: queued.receipt.envelope.command_id.clone(),
            expected_command_revision: queued.revision,
        },
        observed_agent: agent.clone().into(),
    };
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
    for _ in 0..3 {
        append(&recorder, &agent, &mut assembly, "foreground").await;
    }

    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert!(current.revision > agent.revision);
    assert_eq!(
        current.conversation.active_turn,
        agent.conversation.active_turn
    );
    let mut stale = request.clone();
    Arc::make_mut(&mut stale.observed_agent)
        .conversation
        .runtime_generation = Some(9);
    assert_eq!(
        store.cancel_queued_response(stale).await.unwrap_err(),
        CommandLedgerError::Conflict
    );
    assert_eq!(
        store
            .edit_queued_input(QueuedInputReservation {
                cancellation: request.clone(),
                text: "changed".into(),
            })
            .await
            .unwrap(),
        QueuedInputOutcome::StaleObservation
    );
    assert_eq!(
        store
            .get_command(&request.target.source_command_id)
            .await
            .unwrap(),
        Some(queued)
    );

    let result = store.cancel_queued_response(request.clone()).await.unwrap();
    let QueuedCancellationOutcome::Applied(receipt) = &result else {
        panic!("expected cancellation")
    };
    assert_eq!(receipt.response.status, AgentResponseStatus::Cancelled);
    assert!(receipt.response.work.dispatch.is_none());
    assert_eq!(receipt.response.target_turn, None);
    assert_eq!(store.cancel_queued_response(request).await.unwrap(), result);
    let mut withdrawn = current;
    withdrawn.revision += 1;
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(withdrawn));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn paired_interrupt_crosses_usage_only_from_the_post_withdrawal_revision() {
    use super::super::super::work_tests::live_request;
    use layer2_core::sandbox::agent_io::ControlRevisionPolicy;
    use layer3_adapter::{ConversationUpdate, ConversationUsage};

    let (client, name) = database("withdraw_interrupt").await;
    let (store, agent, mut control, _) = composed(&name, &client).await;
    let store = Arc::new(store);
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let queued = record(
        store
            .reserve_command(live_request(&agent, &parent, "queued"))
            .await
            .unwrap(),
    );
    let mut other = live_request(&agent, &parent, "other");
    other.queue_capacity = 8;
    let retained = record(store.reserve_command(other).await.unwrap());
    let mut command = control.command.clone();
    command.key_sha256 = command_key_digest("withdraw").unwrap();
    command.envelope.command_id = layer2_core::ids::AgentCommandId::generate();
    let withdrawal = QueuedCancellationReservation {
        command,
        target: QueuedCancellationTarget {
            response_id: queued.receipt.response_id.clone().unwrap(),
            source_command_id: queued.receipt.envelope.command_id.clone(),
            expected_command_revision: queued.revision,
        },
        observed_agent: agent.clone().into(),
    };
    let cancelled = store
        .cancel_queued_response(withdrawal.clone())
        .await
        .unwrap();
    assert!(matches!(&cancelled, QueuedCancellationOutcome::Applied(_)));
    let mut observed = agent.clone();
    observed.revision += 1;
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), observed);
    assert_eq!(
        store.cancel_queued_response(withdrawal).await.unwrap(),
        cancelled
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), observed);
    control.revision_policy = ControlRevisionPolicy::PairedInterrupt;
    let stale = super::super::interrupting_message::pair(control.clone());
    let before = snapshot(&store).await;
    assert!(store
        .reserve_interrupting_message(stale.clone())
        .await
        .is_err());
    assert_eq!(snapshot(&store).await, before);

    DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            &agent.id,
            agent.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Usage(ConversationUsage {
                turn_id: "source".into(),
                input_tokens: 15,
                output_tokens: 3,
                last_input_tokens: 15,
                last_output_tokens: 3,
                context_used: 18,
                context_window: None,
                counters_reset: false,
            }),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(current.revision, observed.revision + 1);
    assert_eq!(
        current.conversation.active_turn,
        observed.conversation.active_turn
    );
    let before = snapshot(&store).await;
    assert!(store.reserve_interrupting_message(stale).await.is_err());
    assert_eq!(snapshot(&store).await, before);
    control.command.expected_agent_revision = observed.revision;
    control.observed_agent_revision = observed.revision;
    let fresh = super::super::interrupting_message::pair(control);
    let accepted = store
        .reserve_interrupting_message(fresh.clone())
        .await
        .unwrap();
    assert_eq!(
        accepted.control.binding.expected_agent_revision,
        observed.revision
    );
    assert_eq!(
        accepted.control.binding.turn_sequence,
        observed.conversation.active_turn.unwrap()
    );
    assert_eq!(snapshot(&store).await[2].len(), before[2].len() + 2);
    let mut recovery = fresh;
    recovery.control.observed_agent_revision = current.revision;
    assert_eq!(
        store.reserve_interrupting_message(recovery).await.unwrap(),
        accepted
    );
    assert_eq!(snapshot(&store).await[2].len(), before[2].len() + 2);
    assert_eq!(
        store
            .get_command(&retained.receipt.envelope.command_id)
            .await
            .unwrap(),
        Some(retained)
    );
    client.database(&name).drop().await.unwrap();
}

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
    request.revision_policy = layer2_core::sandbox::agent_io::ControlRevisionPolicy::PublicCancel;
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
    let admission_fence = async || {
        snapshot(&store).await[0][0]
            .get_i64("agent_command_admission_fence")
            .unwrap()
    };
    let before_cancel = admission_fence().await;
    let accepted = submit(submission.clone()).await.unwrap();
    assert_eq!(admission_fence().await, before_cancel + 1);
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

async fn publish_event(store: &MongoSandboxStore, agent: &Agent, event: AgentLogKind) -> Agent {
    use layer2_core::sandbox::store::AgentConversationMutation;
    let mut next = agent.clone();
    next.revision += 1;
    next.conversation.last_seq += 1;
    let now = layer2_core::now_rfc3339();
    next.updated_at.clone_from(&now);
    if matches!(
        &event,
        AgentLogKind::OperationDeliveryChanged {
            state: layer2_core::sandbox::AgentOperationDelivery::WriteConfirmed,
            ..
        }
    ) {
        next.conversation
            .operation
            .as_mut()
            .unwrap()
            .mark_write_confirmed(now.clone())
            .unwrap();
    }
    store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: None,
            expected_agent_revision: agent.revision,
            expected_last_seq: agent.conversation.last_seq,
            runtime_generation: agent.conversation.runtime_generation.unwrap(),
            agent: next.clone(),
            appended_at: now,
            agent_logs: vec![event],
        })
        .await
        .unwrap();
    next
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_stop_and_pair_accept_only_same_target_presentation() {
    assert_same_target_presentation(None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_pair_and_stop_retry_original_target_during_output() {
    use std::time::Duration;

    for paired in [false, true] {
        let (client, name) = database("retry_during_output").await;
        let (other, agent, request, _) = composed(&name, &client).await;
        let observed = publish_event(
            &other,
            &agent,
            AgentLogKind::ModeChanged {
                mode: "fixture".into(),
            },
        )
        .await;
        let started = Arc::new(tokio::sync::Notify::new());
        let ready = started.clone();
        let (release, wait) = std::sync::mpsc::channel();
        let wait = Mutex::new(wait);
        let attempts = Arc::new(AtomicU64::new(0));
        let writes = attempts.clone();
        let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            let command = event.command;
            // Stop before the first resource fence, after the snapshot was read.
            let fresh = command.get_array("ops").is_ok_and(|ops| {
                ops.iter().filter_map(|op| op.as_document()).any(|op| {
                    op.get_document("document")
                        .is_ok_and(|doc| doc.contains_key("turn_cancel"))
                })
            }) || command.get_str("update").ok() == Some("agents")
                && command.get_array("updates").is_ok_and(|updates| {
                    updates.iter().filter_map(|op| op.as_document()).any(|op| {
                        op.get_document("u")
                            .and_then(|change| change.get_document("$inc"))
                            .is_ok_and(|fields| {
                                fields.contains_key("agent_command_admission_fence")
                            })
                    })
                });
            if fresh && writes.fetch_add(1, Ordering::Relaxed) == 0 {
                ready.notify_one();
                tokio::task::block_in_place(|| {
                    wait.lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(8))
                        .unwrap()
                });
            }
        }));
        let store = Arc::new(
            MongoSandboxStore::open(&Client::with_options(options).unwrap(), &name)
                .await
                .unwrap(),
        );
        let post = ControlPost::new(&store, &observed, &request.target, paired).await;
        let submit = tokio::spawn(async move { post.assert_replay(&store, paired).await });
        tokio::time::timeout(Duration::from_secs(4), started.notified())
            .await
            .unwrap();
        publish_event(
            &other,
            &observed,
            AgentLogKind::ToolExitCodeReported {
                call_id: "tool".into(),
                exit_code: 0,
            },
        )
        .await;
        release.send(()).unwrap();
        submit.await.unwrap();
        assert!(attempts.load(Ordering::Relaxed) >= 2);
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_stop_and_pair_keep_the_original_target_across_first_output() {
    for incremental in [false, true] {
        assert_same_target_presentation(Some(incremental)).await;
    }
}

async fn assert_same_target_presentation(first_output: Option<bool>) {
    for paired in [false, true] {
        let (client, name) = database("control_presentation").await;
        let (store, agent, mut request, _) = composed(&name, &client).await;
        let store = Arc::new(store);
        let (service, context) = public_service(&store, &agent).await;
        let mode = AgentLogKind::ModeChanged {
            mode: "fixture".into(),
        };
        let observed = if first_output.is_some() {
            let operation = agent.conversation.operation.as_ref().unwrap();
            publish_event(
                &store,
                &agent,
                AgentLogKind::OperationDeliveryChanged {
                    operation_sequence: operation.sequence,
                    operation: operation.intent.kind(),
                    state: layer2_core::sandbox::AgentOperationDelivery::WriteConfirmed,
                },
            )
            .await
        } else {
            publish_event(&store, &agent, mode.clone()).await
        };
        use layer2_core::sandbox::agent_io::ControlRevisionPolicy;
        request.revision_policy = if paired {
            ControlRevisionPolicy::PairedInterrupt
        } else {
            ControlRevisionPolicy::PublicCancel
        };
        request.command.expected_agent_revision = observed.revision;
        request.observed_agent_revision = observed.revision;
        // Neither provisional observation authorizes a write. Reservation
        // below still has to prove the original target and revision.
        let before = snapshot(&store).await;
        assert_eq!(
            store
                .inspect_targeted_control(request.clone())
                .await
                .unwrap(),
            TargetedControlInspection::Missing
        );
        assert!(
            snapshot(&store).await == before,
            "inspection wrote before output"
        );
        if let Some(incremental) = first_output {
            append(
                &DurableAgentUpdateRecorder::with_incremental_output_policy(
                    store.clone(),
                    Arc::default(),
                    None,
                    false,
                    false,
                    None,
                    incremental,
                ),
                &observed,
                &mut AgentMessageAssembly::default(),
                "first",
            )
            .await;
        } else {
            let progressed = publish_event(
                &store,
                &observed,
                AgentLogKind::ToolExitCodeReported {
                    call_id: "tool".into(),
                    exit_code: 0,
                },
            )
            .await;
            publish_event(&store, &progressed, mode).await;
        }
        let after = snapshot(&store).await;
        request.observed_agent_revision =
            store.get_agent(&agent.id).await.unwrap().unwrap().revision;
        // Hold both resource rows in a competing transaction. Inspection
        // should read the committed snapshot without competing for either.
        let mut writer = client.start_session().await.unwrap();
        start_transaction(&mut writer).await.unwrap();
        for (collection, id) in [
            (&store.agents, agent.id.as_str()),
            (&store.sandboxes, agent.sandbox_id.as_str()),
        ] {
            let result = collection
                .update_one(
                    doc! { "_id": id },
                    doc! { "$inc": { "agent_command_admission_fence": 1_i64 } },
                )
                .session(&mut writer)
                .await
                .unwrap();
            assert_eq!(result.modified_count, 1);
        }
        let inspection = store.inspect_targeted_control(request.clone()).await;
        writer.abort_transaction().await.unwrap();
        assert_eq!(
            inspection.unwrap(),
            TargetedControlInspection::MissingAfterOutputAdvance
        );
        assert!(
            snapshot(&store).await == after,
            "inspection wrote after output"
        );
        if paired {
            let submit = || {
                service.interrupt_with_message(
                    &context,
                    "fixture",
                    CommandSubmissionSource::Api,
                    InterruptingMessageSubmission {
                        agent_id: agent.id.clone(),
                        target: request.target.clone(),
                        expected_agent_revision: observed.revision,
                        text: "next".into(),
                        idempotency_key: "presentation-pair".into(),
                    },
                )
            };
            let accepted = submit()
                .await
                .expect("same-target presentation must admit the original pair");
            assert_eq!(accepted.expected_agent_revision, observed.revision);
            assert_eq!(accepted.target, request.target);
            assert_eq!(submit().await.unwrap(), accepted);
        } else {
            let submit = || {
                service.admit_response_control(
                    &context,
                    "fixture",
                    CommandSubmissionSource::Api,
                    TargetedControlSubmission {
                        agent_id: agent.id.clone(),
                        target: request.target.clone(),
                        expected_agent_revision: observed.revision,
                        command: AgentCommand::Interrupt,
                        idempotency_key: "presentation-stop".into(),
                    },
                )
            };
            let accepted = submit()
                .await
                .expect("same-target presentation must admit the original Stop");
            assert_eq!(accepted.expected_agent_revision, observed.revision);
            assert_eq!(accepted.target, request.target);
            assert_eq!(submit().await.unwrap(), accepted);
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn old_definitive_refusal_and_user_writes_break_presentation_authority() {
    use layer2_core::sandbox::agent_io::ControlRevisionPolicy;
    let (client, name) = database("presentation_refusal").await;
    let (store, agent, mut request, _) = composed(&name, &client).await;
    let mode = AgentLogKind::ModeChanged {
        mode: "fixture".into(),
    };
    let observed = publish_event(&store, &agent, mode.clone()).await;
    let advanced = publish_event(&store, &observed, mode.clone()).await;
    request.command.expected_agent_revision = observed.revision;
    request.observed_agent_revision = advanced.revision;
    // The strict legacy paired reader commits absence and writes the ordinary fence.
    assert_eq!(
        store
            .inspect_targeted_control(request.clone())
            .await
            .unwrap(),
        TargetedControlInspection::NotAdmitted
    );
    request.revision_policy = ControlRevisionPolicy::PairedInterrupt;
    let next = publish_event(&store, &advanced, mode.clone()).await;
    request.observed_agent_revision = next.revision;
    assert_eq!(
        store
            .inspect_targeted_control(request.clone())
            .await
            .unwrap(),
        TargetedControlInspection::NotAdmitted
    );
    let before = snapshot(&store).await;
    assert!(store
        .reserve_interrupting_message(super::super::interrupting_message::pair(request.clone()))
        .await
        .is_err());
    assert_eq!(&snapshot(&store).await[2..], &before[2..]);

    // A different user input can be admitted without changing the aggregate revision.
    // Publication after that input may not extend an observation from before it.
    let start = publish_event(&store, &next, mode.clone()).await;
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    store
        .reserve_command(super::super::super::work_tests::live_request(
            &start,
            &parent,
            "other-input",
        ))
        .await
        .unwrap();
    let end = publish_event(&store, &start, mode).await;
    request.command.expected_agent_revision = start.revision;
    request.observed_agent_revision = end.revision;
    assert_eq!(
        store.inspect_targeted_control(request).await.unwrap(),
        TargetedControlInspection::NotAdmitted
    );
    client.database(&name).drop().await.unwrap();
}

#[path = "claimed_interrupt_output_tests.rs"]
mod dispatch;

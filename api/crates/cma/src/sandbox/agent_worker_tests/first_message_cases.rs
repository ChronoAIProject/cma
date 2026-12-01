use super::*;

pub(super) async fn enable_startup_budget(database: &mongodb::Database) {
    use layer2_core::budget::{BudgetPolicy, BudgetSettings, PlatformBudgetPolicy};
    use mongodb::bson::{doc, Document};

    let settings = BudgetSettings {
        enabled: true,
        platform: Some(PlatformBudgetPolicy {
            period_cap: 10_000,
            period_start: "2026-01-01T00:00:00Z".into(),
            period_end: "2100-01-01T00:00:00Z".into(),
            warning_percent: 80,
            stop_percent: 100,
            protected_reserve: 0,
            lag_allowance: 0,
            cloud: None,
        }),
        default_policy: Some(BudgetPolicy {
            owner_day_limit: 100,
            turn_limit: 10,
            max_calls_per_turn: 10,
            day_timezone: "UTC".into(),
            input_token_units: 1,
            output_token_units: 1,
            max_unobserved_units: 1,
            usage_timeout_seconds: 60,
        }),
        ..Default::default()
    };
    settings.validate().unwrap();
    let result = database
        .collection::<Document>("platform_settings")
        .update_one(
            doc! {"_id": "platform"},
            doc! {"$set": {"settings.model_budget": mongodb::bson::serialize_to_bson(&settings).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
}

pub(super) async fn crash_before_first_prompt_write_keeps_the_original_binding() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use layer2_core::ids::AgentCommandId;
    use layer2_core::sandbox::agent_io::AgentCommandStore;
    use layer2_core::sandbox::AgentOperationDelivery;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let mut fixture = Fixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await;
    let agent = fixture
        .harness
        .admit_with_first_message("crash-before-write", Vec::new(), Some("Run once"))
        .await;
    fixture.run_startup(&agent.id).await;
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
    let ready = fixture.harness.stored(&agent.id).await;
    let command = fixture.command(&agent).await.unwrap();
    let lease_fence = u64::try_from(command.get_i64("startup_release_fence").unwrap()).unwrap();
    let id = AgentCommandId(command.get_str("_id").unwrap().into());
    let authority = fixture.authority(&agent).await;
    fixture.harness.registry.detach_owner(&authority.token);
    let (entered, before_write) = tokio::sync::oneshot::channel();
    let (cancel, cancelled) = tokio::sync::oneshot::channel();
    let gate = Arc::new(Mutex::new(Some((entered, cancelled))));
    let input = ConversationInputSender::spawn(1, move |input| {
        let gate = gate.lock().unwrap().take();
        async move {
            assert!(matches!(
                input,
                ConversationInput::Prompt(_) | ConversationInput::RecoverablePrompt { .. }
            ));
            let (entered, cancelled) =
                gate.expect("only the original dispatch can reach the writer");
            entered.send(()).unwrap();
            cancelled.await.unwrap();
            Err(AdapterError::PromptNotWritten(
                "fixture writer retired".into(),
            ))
        }
    });
    let (_updates, receive) = mpsc::channel(4);
    authority
        .run(async {
            let registry = &fixture.harness.registry;
            let attachment = registry
                .attach(
                    agent.id.clone(),
                    ready.conversation.conversation_id.clone().unwrap(),
                    ready.conversation.runtime_generation.unwrap(),
                    lease_fence,
                    ready.capabilities.clone(),
                    input,
                    receive,
                    Arc::new(NoopRecorder),
                )
                .unwrap();
            registry.publish_and_activate(&attachment).unwrap();
        })
        .await
        .unwrap();
    let worker = super::sdk_conformance_tests::command_worker_for_startup(
        &fixture.harness,
        "crashed-command",
    )
    .await;
    tokio::time::timeout(Duration::from_secs(10), async {
        let run = authority.run(worker.run_scheduled(&id));
        tokio::pin!(run);
        tokio::select! {
            reached = before_write => reached.expect("dispatch reached its writer"),
            result = &mut run => panic!("dispatch completed before the write boundary: {result:?}"),
        }
        let bound = fixture
            .harness
            .store
            .get_command(&id)
            .await
            .unwrap()
            .unwrap();
        assert!(bound.work.dispatch.is_some());
        assert_eq!(
            fixture
                .harness
                .stored(&agent.id)
                .await
                .conversation
                .operation
                .unwrap()
                .state,
            AgentOperationDelivery::DispatchFenced
        );
    })
    .await
    .expect("bounded pause after the durable dispatch bind");
    // The worker disappeared before the proof returned. A later worker can
    // reconcile the binding, but has no durable permission to send again.
    cancel.send(()).unwrap();
    let original = fixture
        .harness
        .store
        .get_command(&id)
        .await
        .unwrap()
        .unwrap();
    let successor = super::sdk_conformance_tests::command_worker_for_startup(
        &fixture.harness,
        "successor-after-crash",
    )
    .await;
    authority
        .run(successor.run_scheduled(&id))
        .await
        .unwrap()
        .unwrap();
    let retained = fixture
        .harness
        .store
        .get_command(&id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.receipt, original.receipt);
    assert_eq!(retained.work.dispatch, original.work.dispatch);
    assert!(fixture.harness.backend.prompt_acceptances().is_empty());
    assert!(fixture.wake.is_empty());
    fixture.database.drop().await.unwrap();
}

pub(super) async fn recover_startup_attachment(
    fixture: &mut super::first_message_contention_tests::scoped_startup::Fixture,
    ready: &Agent,
    authority: &Arc<layer2_core::agent_ownership::Authority>,
    command_id: &layer2_core::ids::AgentCommandId,
) {
    fixture.harness.registry.detach_owner(&authority.token);
    let original_command = fixture.command(ready).await.unwrap();
    let release = original_command.get_i64("startup_release_fence").unwrap();
    let worker = super::sdk_conformance_tests::command_worker_for_startup(
        &fixture.harness,
        "waiting-for-retained-attachment",
    )
    .await;
    authority
        .run(worker.run_one(command_id))
        .await
        .unwrap()
        .unwrap();
    assert!(fixture.harness.backend.prompt_acceptances().is_empty());
    assert!(fixture.wake.is_empty());
    let awaiting_attachment = fixture.command(ready).await.unwrap();
    assert_eq!(awaiting_attachment.get("_id"), original_command.get("_id"));
    assert_eq!(
        awaiting_attachment
            .get_i64("startup_release_fence")
            .unwrap(),
        release
    );
    assert_eq!(awaiting_attachment.get_str("status").unwrap(), "queued");

    assert_eq!(fixture.reconcile_connections().await, 1);
    assert_eq!(fixture.wake.try_recv().unwrap(), ready.id);
    assert_eq!(fixture.reconcile_connections().await, 0);
    assert!(fixture.wake.is_empty());
    assert_eq!(fixture.command(ready).await.unwrap(), awaiting_attachment);
    let slot = layer3_adapter::AgentSlot::new(ready.id.as_str());
    let prompt = layer3_adapter::PromptIdentity::new(
        ready.conversation.conversation_id.as_deref().unwrap(),
        ready.conversation.runtime_generation.unwrap(),
        ready.conversation.last_seq.checked_add(2).unwrap(),
    );
    fixture.harness.backend.lose_next_prompt_acknowledgement(
        &fixture.harness.runtime,
        &slot,
        &prompt,
    );
}

#[tokio::test(start_paused = true)]
async fn worker_dispatches_a_configured_first_message_and_retires_lifecycle_work() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("first-message", Vec::new(), Some("Inspect the workspace"))
        .await;
    for _ in 0..6 {
        harness.run(&agent.id, harness.now).await;
    }

    let dispatched = harness.stored(&agent.id).await;
    let first = dispatched.conversation.first_message.as_ref().unwrap();
    assert_eq!(dispatched.status, AgentStatus::Working);
    assert_eq!(dispatched.work.step, AgentWorkStep::None);
    assert_eq!(first.state, FirstMessageDelivery::WriteConfirmed);
    assert_eq!(first.attempt, 1);
    let logs = harness.store.agent_log(&agent.id, 0, 40).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn restart_reattaches_without_overwriting_first_message_work() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message(
            "restart-first-message",
            Vec::new(),
            Some("Inspect after restart"),
        )
        .await;
    for _ in 0..5 {
        harness.run(&agent.id, harness.now).await;
    }
    let dispatching = harness.stored(&agent.id).await;
    assert_eq!(dispatching.work.step, AgentWorkStep::DispatchFirstMessage);
    assert_eq!(
        dispatching
            .conversation
            .first_message
            .as_ref()
            .unwrap()
            .state,
        FirstMessageDelivery::Queued
    );
    harness.registry.fence(
        &dispatching.id,
        dispatching.conversation.runtime_generation,
        dispatching.work.next_fence - 1,
    );

    assert_eq!(
        harness
            .worker
            .reconcile_connections(harness.now)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        harness.stored(&agent.id).await.work.step,
        AgentWorkStep::DispatchFirstMessage
    );
    harness.run(&agent.id, harness.now).await;

    let recovered = harness.stored(&agent.id).await;
    assert_eq!(recovered.status, AgentStatus::Working);
    assert_eq!(recovered.work.step, AgentWorkStep::None);
    assert_eq!(
        recovered.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::WriteConfirmed
    );
    assert_eq!(
        harness
            .store
            .agent_log(&agent.id, 0, 40)
            .await
            .unwrap()
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn worker_completes_an_unconfigured_dispatch_step_without_runtime_input() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness.admit("unconfigured-dispatch", Vec::new()).await;
    let mut ready = harness.drive_ready(&agent.id).await;
    let expected = ready.revision;
    ready
        .work
        .schedule(AgentWorkStep::DispatchFirstMessage, rfc3339_at(harness.now));
    ready.revision += 1;
    harness.store.save_agent(expected, ready).await.unwrap();

    harness.run(&agent.id, harness.now).await;
    let completed = harness.stored(&agent.id).await;
    assert_eq!(completed.status, AgentStatus::Ready);
    assert_eq!(completed.work.step, AgentWorkStep::None);
    assert!(completed.conversation.first_message.is_none());
}

#[tokio::test(start_paused = true)]
async fn worker_retries_only_a_proven_first_message_pre_write_failure() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("retry-first", Vec::new(), Some("Run checks"))
        .await;
    for _ in 0..5 {
        harness.run(&agent.id, harness.now).await;
    }
    let dispatching = harness.stored(&agent.id).await;
    assert_eq!(dispatching.work.step, AgentWorkStep::DispatchFirstMessage);

    let refusing = ConversationInputSender::spawn(1, |_| async {
        Err(AdapterError::PromptNotWritten("retired writer".into()))
    });
    let _updates = harness.replace_input(&dispatching, dispatching.work.next_fence, refusing);
    harness.run(&agent.id, harness.now).await;

    let retrying = harness.stored(&agent.id).await;
    assert_eq!(retrying.status, AgentStatus::Ready);
    assert_eq!(retrying.work.step, AgentWorkStep::DispatchFirstMessage);
    assert_eq!(retrying.work.attempts, 1);
    assert_eq!(
        retrying.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::Queued
    );

    let working = ConversationInputSender::spawn(1, |_| async { Ok(()) });
    let _updates = harness.replace_input(&retrying, retrying.work.next_fence, working);
    let retry_at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&retrying.work.ready_at).unwrap());
    assert!(harness.worker.run_one(&agent.id, retry_at).await.unwrap());
    let accepted = harness.stored(&agent.id).await;
    assert_eq!(accepted.work.step, AgentWorkStep::None);
    assert_eq!(
        accepted.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::WriteConfirmed
    );
}

#[tokio::test(start_paused = true)]
async fn worker_retires_ambiguous_first_message_work_into_explicit_recovery() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("ambiguous-first", Vec::new(), Some("Run migration"))
        .await;
    for _ in 0..5 {
        harness.run(&agent.id, harness.now).await;
    }
    let dispatching = harness.stored(&agent.id).await;
    let ambiguous = ConversationInputSender::spawn(1, |_| async {
        Err(AdapterError::Unavailable(
            "receipt lost after admission".into(),
        ))
    });
    let _updates = harness.replace_input(&dispatching, dispatching.work.next_fence, ambiguous);

    harness.run(&agent.id, harness.now).await;
    let recovery = harness.stored(&agent.id).await;
    assert_eq!(recovery.status, AgentStatus::Working);
    assert_eq!(recovery.work.step, AgentWorkStep::None);
    assert_eq!(
        recovery.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::RecoveryRequired
    );
}

#[tokio::test(start_paused = true)]
async fn worker_does_not_resend_a_first_message_fenced_by_the_same_lease() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("in-progress-first", Vec::new(), Some("Keep running"))
        .await;
    for _ in 0..5 {
        harness.run(&agent.id, harness.now).await;
    }
    let stamp = rfc3339_at(harness.now);
    let claimed = harness
        .store
        .claim_agent_work(
            &agent.id,
            "agent-worker",
            stamp.clone(),
            rfc3339_at(harness.now + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap();
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    let expected_last_seq = claimed.conversation.last_seq;
    let mut fenced = claimed.clone();
    let fence_sequence = expected_last_seq + 1;
    let turn_sequence = fence_sequence + 1;
    fenced
        .conversation
        .first_message
        .as_mut()
        .unwrap()
        .fence_dispatch_for(turn_sequence, fence_sequence, fence, stamp.clone())
        .unwrap();
    fenced.conversation.active_turn = Some(turn_sequence);
    fenced
        .transition(AgentStatus::Working, stamp.clone(), None)
        .unwrap();
    let logs = vec![
        AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::DispatchFenced,
            recovery_generation: 1,
        },
        AgentLogKind::TurnStarted {
            model: None,
            turn_sequence,
            origin_key: Some("in-progress-first".into()),
        },
        AgentLogKind::OwnerMessage {
            content: "Keep running".into(),
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Working,
        },
    ];
    fenced.conversation.last_seq += u64::try_from(logs.len()).unwrap();
    let parent = layer2_core::sandbox::store::SandboxStore::get_sandbox(
        harness.store.as_ref(),
        &claimed.sandbox_id,
    )
    .await
    .unwrap()
    .unwrap();
    harness
        .store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(layer2_core::sandbox::store::SandboxMutationGuard::capture(
                &parent,
            )),
            expected_agent_revision: claimed.revision,
            expected_last_seq,
            runtime_generation: claimed.conversation.runtime_generation.unwrap(),
            agent: fenced.clone(),
            appended_at: stamp,
            agent_logs: logs,
        })
        .await
        .unwrap();

    harness
        .worker
        .dispatch_first_message(claimed, harness.now)
        .await
        .unwrap();
    assert_eq!(harness.stored(&agent.id).await, fenced);
}

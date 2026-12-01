use super::*;
use layer2_core::sandbox::agent_io::{AdmissionReceipt, AgentCommandStore, AgentResponseStatus};
use layer2_core::sandbox::store::AgentStartupPublication;
use layer2_core::sandbox::AgentOperationDelivery;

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

pub(super) async fn memory_ready_first_message(
    text: &str,
) -> (Harness, Agent, AdmissionReceipt, u64) {
    use super::startup_scheduling_tests::{claim_memory_startup, memory_startup_receipt};

    let mut harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("first-message", Vec::new(), Some(text))
        .await;
    let claim = claim_memory_startup(&harness, &agent).await;
    let proof = memory_startup_receipt(&harness, &claim).await;
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(harness.now))
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    (
        harness,
        ready,
        claim.first_command.unwrap(),
        claim.lease.op_fence,
    )
}

#[tokio::test]
async fn restart_reattaches_without_overwriting_first_message_work() {
    let (harness, ready, original, fence) =
        memory_ready_first_message("Inspect after restart").await;
    let id = &original.envelope.command_id;
    let initial = harness.store.get_command(id).await.unwrap().unwrap();
    let worker =
        super::sdk_conformance_tests::command_worker_for_startup(&harness, "waiting-worker").await;
    worker.run_scheduled(id).await.unwrap();
    assert_eq!(
        harness.store.get_command(id).await.unwrap().unwrap(),
        initial
    );
    assert_eq!(harness.stored(&ready.id).await, ready);

    let input = ConversationInputSender::spawn(1, |_| async { Ok(()) });
    let _updates = harness.replace_input(&ready, fence, input);
    let worker =
        super::sdk_conformance_tests::command_worker_for_startup(&harness, "successor-worker")
            .await;
    worker.run_scheduled(id).await.unwrap();
    let recovered = harness.stored(&ready.id).await;
    assert_eq!(recovered.status, AgentStatus::Working);
    assert_eq!(
        recovered.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    let command = harness.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(command.receipt, original);
    assert!(command.work.lease.is_none());
    assert_eq!(
        command.work.dispatch.unwrap().turn_sequence,
        recovered.conversation.active_turn.unwrap()
    );
    let logs = harness.store.agent_log(&ready.id, 0, 40).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn proven_and_ambiguous_first_prompt_refusals_remain_distinct() {
    for (failure, expected, expected_status) in [
        (
            AdapterError::PromptNotWritten("retired writer".into()),
            AgentOperationDelivery::PreWriteFailed,
            AgentStatus::Ready,
        ),
        (
            AdapterError::Unavailable("receipt lost after admission".into()),
            AgentOperationDelivery::RecoveryRequired,
            AgentStatus::Working,
        ),
    ] {
        let (harness, ready, original, fence) = memory_ready_first_message("Run checks").await;
        let id = &original.envelope.command_id;
        let attempts = Arc::new(AtomicUsize::new(0));
        let input = ConversationInputSender::spawn(1, {
            let attempts = attempts.clone();
            move |_| {
                attempts.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Err(failure.clone()))
            }
        });
        let _updates = harness.replace_input(&ready, fence, input);
        for holder in ["first-command-worker", "restarted-command-worker"] {
            let worker =
                super::sdk_conformance_tests::command_worker_for_startup(&harness, holder).await;
            worker.run_scheduled(id).await.unwrap();
        }
        let observed = harness.stored(&ready.id).await;
        assert_eq!(observed.status, expected_status);
        assert_eq!(observed.conversation.operation.unwrap().state, expected);
        let command = harness.store.get_command(id).await.unwrap().unwrap();
        assert_eq!(command.receipt, original);
        assert_eq!(
            command.status == AgentResponseStatus::Failed,
            expected == AgentOperationDelivery::PreWriteFailed
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
    }
}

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

pub(super) use super::first_message_publication_tests::crash_before_first_prompt_write_keeps_the_original_binding;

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

    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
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

pub(super) async fn late_first_prompt_survives_held_open_and_dispatches_once_after_retry() {
    use super::first_message_contention_tests::scoped_startup;
    use layer2_core::ids::AgentCommandId;
    use layer2_core::profiles::content_digest;
    use layer2_core::resource_access::ResourceActor;
    use mongodb::bson::{doc, DateTime, Document};
    use mongodb::Client;

    const PROMPT: &str = "Inspect the prepared workspace";

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let mut fixture = scoped_startup::Fixture::new(client.clone()).await;
    enable_startup_budget(&fixture.database).await;
    let h = &fixture.harness;
    let workspace = &h.workspace;
    let mut profile = agent_profile(Vec::new());
    profile.digest = content_digest(&profile.content).unwrap();
    let origin = AgentOrigin::Trigger {
        trigger_id: "trg_late_prompt_fixture".into(),
        launch_id: "lch_late_prompt_fixture".into(),
    };
    let original_admission = AgentAdmission {
        binding: None,
        created_by: None,
        owner: workspace.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        profile,
        capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        title: None,
        first_message: None,
        creation_key: format!("trigger-profile:{}", content_digest(&origin).unwrap()),
        origin,
        event_at: rfc3339_at(SystemTime::now()),
    };
    let agent = h
        .store
        .admit_agent(original_admission.clone())
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    assert_eq!(agent.status, AgentStatus::Starting);
    assert!(fixture.command(&agent).await.is_none());
    let launch = super::startup_cases::retained_launch_for_first_prompt(
        client,
        fixture.database.name(),
        h,
        &agent,
        PROMPT,
    )
    .await;
    let original_lease = fixture.admitted_lease(&agent.id).await;
    let key = original_lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release) = h
        .backend
        .pause_open_agent_complete_reply(&h.runtime, key.as_str());

    let (pending, settled_open) = tokio::time::timeout(Duration::from_secs(10), async {
        let attempt = fixture.try_run_startup_if_due(&agent.id);
        tokio::pin!(attempt);
        tokio::select! {
            settled = settled => settled.expect("Open must finish at the receiver"),
            finished = &mut attempt => panic!("startup returned before Open reply: {finished:?}"),
        }
        let settled_open = h.backend.snapshot(&h.runtime).await.unwrap();
        assert_eq!(settled_open.agents.len(), 1);
        assert_eq!(settled_open.worktrees.len(), 1);
        assert_eq!(settled_open.homes.len(), 1);
        let mut admission = original_admission;
        admission.origin = AgentOrigin::Trigger {
            trigger_id: launch.trigger_id.to_string(),
            launch_id: launch.id.to_string(),
        };
        admission.creation_key = format!("trigger:{}", content_digest(&admission.origin).unwrap());
        admission.created_by = Some(ResourceActor::Trigger {
            subject: agent.owner.clone(),
            launch_id: launch.id,
        });
        admission.event_at = rfc3339_at(SystemTime::now());
        admission.first_message = Some(
            FirstMessageRecord::new(&admission.creation_key, PROMPT, &admission.event_at).unwrap(),
        );
        let reused = h
            .store
            .admit_agent_reusing_profile(admission)
            .await
            .unwrap();
        assert!(matches!(&reused, AgentAdmissionResult::Existing(_)));
        assert_eq!(reused.creation().agent.id, agent.id);
        assert_eq!(reused.creation().agent.worktree_id, agent.worktree_id);
        assert_eq!(reused.creation().worktree.id, agent.worktree_id);
        let pending = fixture.command(&agent).await.unwrap();
        assert_eq!(pending.get_str("status").unwrap(), "pending_startup");
        assert!(fixture.wake.is_empty());
        assert!(h.backend.prompt_acceptances().is_empty());

        release.send(()).unwrap();
        let outcome = attempt.await.unwrap();
        assert!(!matches!(
            outcome,
            Some(super::super::agent_worker::ScheduleOutcome::Completed)
        ));
        (pending, settled_open)
    })
    .await
    .expect("bounded late first-prompt admission");

    let starting = h.stored(&agent.id).await;
    assert_eq!(starting.status, AgentStatus::Starting);
    assert!(starting.conversation.conversation_id.is_none());
    assert_eq!(fixture.command(&agent).await.unwrap(), pending);
    assert!(fixture.wake.is_empty());
    // Expire the old claim inside the disposable fixture. The normal claim
    // transaction must take over the original operation and receiver effect.
    let previous_claim = fixture.admitted_lease(&agent.id).await;
    let previous_fence = i64::try_from(previous_claim.op_fence).unwrap();
    let changed = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": agent.id.as_str(), "op_lease.op_id": &previous_claim.op_id,
            "op_lease.op_fence": previous_fence, "status": "starting"},
            doc! {"$set": {
                "op_lease.lease_until_ms": DateTime::now().timestamp_millis() - 1,
                "work_ready_at": rfc3339_at(SystemTime::now()),
            }},
        )
        .await
        .unwrap();
    assert_eq!(changed.matched_count, 1);
    assert!(matches!(
        fixture.run_startup(&agent.id).await,
        super::super::agent_worker::ScheduleOutcome::Completed
    ));
    assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
    assert!(fixture.wake.is_empty());

    let ready = h.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(h.backend.snapshot(&h.runtime).await.unwrap(), settled_open);
    let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
    let conversation = settled_open.agents[&slot].to_string();
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    let opens = h.backend.open_agent_complete_observations();
    assert!(opens.len() >= 2);
    assert!(opens.iter().all(|effect| {
        effect.request.request.rt_op_id == key.as_str()
            && effect.request.request.resources.agent_id == slot
    }));

    let released = fixture.command(&agent).await.unwrap();
    assert_eq!(released.get("_id"), pending.get("_id"));
    assert_eq!(released.get_str("status").unwrap(), "queued");
    assert!(released.get_i64("startup_release_fence").unwrap() > previous_fence);
    let authority = fixture.authority(&ready).await;
    let command_id = AgentCommandId(released.get_str("_id").unwrap().into());
    for holder in ["first-command-worker", "replacement-command-worker"] {
        let worker = super::sdk_conformance_tests::command_worker_for_startup(h, holder).await;
        authority
            .run(worker.run_scheduled(&command_id))
            .await
            .unwrap()
            .unwrap();
    }
    let accepts = h.backend.prompt_acceptances();
    let [prompt] = accepts.as_slice() else {
        panic!(
            "expected one native first-prompt acceptance, got {}",
            accepts.len()
        );
    };
    assert_eq!(prompt.slot, slot);
    assert_eq!(
        prompt.conversation_id,
        layer3_adapter::ConversationId::new(conversation.as_str())
    );
    assert!(matches!(
        prompt.content.as_slice(),
        [layer3_adapter::ContentBlock::Text(text)] if text.text == PROMPT
    ));
    let command = h.store.get_command(&command_id).await.unwrap().unwrap();
    assert_eq!(command.receipt.envelope.command_id, command_id);
    let turn = command.work.dispatch.unwrap();
    assert_eq!(
        prompt.prompt_id,
        layer3_adapter::PromptIdentity::new(
            &conversation,
            turn.runtime_generation,
            turn.turn_sequence
        )
    );
    let logs = h.store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
    assert_eq!(
        fixture
            .command(&agent)
            .await
            .unwrap()
            .get_i64("startup_release_fence")
            .unwrap(),
        released.get_i64("startup_release_fence").unwrap()
    );
    assert_eq!(
        fixture
            .database
            .collection::<Document>("agent_commands")
            .count_documents(doc! {"agent_id": agent.id.as_str()})
            .await
            .unwrap(),
        1
    );
    fixture.database.drop().await.unwrap();
}

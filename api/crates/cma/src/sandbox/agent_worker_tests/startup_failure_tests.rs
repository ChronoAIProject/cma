use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::store::agent_log_segments::startup_failure::tests::configure_funding;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::sandbox::agent_io::AgentResponseStatus;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::{doc, Document};

const STARTUP_PROMPT: &str = "Wait for input";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_replay_refuses_invalid_skill_locator_without_dispatch() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use super::lifecycle_mongo::install_mongo_worker;
    use super::settings_replay_tests::test_client;
    use super::skill_material_tests::runtime_skill;

    let selected = runtime_skill("7.0", 'a', "fixture");
    let skills = ScriptedSkills::new([Ok(vec![selected])]);
    let mut fixture = Fixture::with_skills(test_client().await, false, false, skills.clone()).await;
    install_mongo_worker(&mut fixture, skills.clone());
    let harness = &fixture.harness;
    let agent = harness
        .admit(
            "invalid-pinned-locator",
            vec![SkillRef {
                source: SkillSource::Ornn,
                id: SkillId::new("research"),
                version: None,
            }],
        )
        .await;
    let lease = fixture.admitted_lease(&agent.id).await;
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    harness
        .backend
        .lose_next_lifecycle_response(&harness.runtime, key.as_str());
    assert_eq!(
        fixture.run_startup(&agent.id).await,
        ScheduleOutcome::Completed
    );
    let pending = harness.stored(&agent.id).await;
    assert_eq!(pending.status, AgentStatus::Starting);
    assert_eq!(fixture.open_calls(), 1);
    let agents = fixture.database.collection::<Document>("agents");
    let update = agents.update_one(
        doc! {"_id": agent.id.as_str(), "startup_open_payload.rt_op_id": key.as_str()},
        doc! {"$set": {"startup_open_payload.resources.skills.0.source_url": "http://skills.example/archive"}},
    ).await.unwrap();
    assert_eq!(update.modified_count, 1);
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            fixture.coordinator.maintain().await.unwrap();
            if fixture.run_startup_if_due(&agent.id).await == Some(ScheduleOutcome::Completed) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("startup must refuse the retained locator");
    let failed = harness.stored(&agent.id).await;
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(failed.failure.unwrap().class, "agent_skill_invalid");
    assert_eq!(failed.work.resolved_skills, pending.work.resolved_skills);
    assert!(failed.work.resolved_skills.is_some());
    assert_eq!(fixture.open_calls(), 1);
    assert_eq!(skills.calls.load(Ordering::Relaxed), 1);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn desktop_retry_stays_due_after_publication_reads_cross_a_second_boundary() {
    for read_ms in [0, 200, 2_100, 30_000] {
        let (fixture, receiver) = scoped_receiver().await;
        let harness = &fixture.harness;
        harness.backend.record_receiver_observations();
        let (admitted, command_id) =
            pending_startup_command(&fixture, "desktop-retry-boundary").await;
        let original_command = harness
            .store
            .get_command(&command_id)
            .await
            .unwrap()
            .unwrap();
        let candidate = fixture.candidate(&admitted.id).await;
        let claimed = fixture.lease(&admitted.id).await;
        assert_eq!(claimed.op_kind, MajorOpKind::StartAgent);
        assert_eq!(claimed.phase, OpExecPhase::Executing);

        receiver.refuse_after(
            ReceiverEffect::Open,
            AdapterError::Unavailable("synthetic unavailable desktop preparation".into()),
            Duration::from_millis(read_ms),
        );
        let before = mongodb::bson::DateTime::now().timestamp_millis();
        let outcome = tokio::select! {
            outcome = fixture.run(&candidate) => outcome,
            _ = async {
                loop {
                    tokio::time::sleep(Duration::from_millis(
                        layer2_core::agent_ownership::HEARTBEAT_INTERVAL_MS,
                    )).await;
                    tokio::try_join!(
                        fixture.coordinator.maintain(),
                        fixture.coordinator.renew_tracked_lifecycle_leases(),
                    ).unwrap();
                }
            } => unreachable!("ownership maintenance runs until startup returns"),
        };
        let after = mongodb::bson::DateTime::now().timestamp_millis();
        let retry = harness.stored(&admitted.id).await;
        let pending = fixture.lease(&admitted.id).await;
        let due = mongodb::bson::DateTime::parse_rfc3339_str(&retry.work.ready_at)
            .unwrap()
            .timestamp_millis();
        assert_eq!(retry.status, AgentStatus::Starting);
        assert_eq!(
            retry.work.attempts,
            1,
            "delay={read_ms}ms, outcome={outcome:?}, Open calls={}, lease={pending:?}",
            receiver.count(ReceiverEffect::Open)
        );
        assert_eq!(pending.op_id, claimed.op_id);
        assert_eq!(pending.originating_fence(), claimed.originating_fence());
        assert_eq!(pending.deadline_at_ms, claimed.deadline_at_ms);
        assert_eq!(pending.phase, OpExecPhase::Executing);
        assert!(due >= before + i64::try_from(read_ms).unwrap());
        assert!(due <= after + 1_000);
        assert!(pending.lease_until_ms <= due);
        assert!(due <= pending.deadline_at_ms);
        assert_eq!(
            retry.conversation.first_message,
            admitted.conversation.first_message
        );
        assert_eq!(
            retry.conversation.conversation_id,
            admitted.conversation.conversation_id
        );
        assert_eq!(
            harness
                .store
                .get_command(&command_id)
                .await
                .unwrap()
                .unwrap(),
            original_command
        );
        assert!(harness.backend.prompt_acceptances().is_empty());
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        fixture.database.drop().await.unwrap();
    }
}

pub(super) async fn pending_startup_command(
    fixture: &ScopedDeleteFixture,
    key: &str,
) -> (Agent, layer2_core::ids::AgentCommandId) {
    let harness = &fixture.harness;
    configure_funding(&fixture.database, &harness.workspace.owner).await;
    let agent = harness
        .admit_with_first_message(key, vec![], Some(STARTUP_PROMPT))
        .await;
    let command = fixture
        .database
        .collection::<Document>("agent_commands")
        .find_one(doc! {"agent_id": agent.id.as_str(), "status": "pending_startup"})
        .await
        .unwrap()
        .expect("admission persists the original first command");
    let id = layer2_core::ids::AgentCommandId(command.get_str("_id").unwrap().to_owned());
    (agent, id)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_open_settles_the_undispatched_first_message_and_retains_creation_replay() {
    let (fixture, receiver) = scoped_receiver().await;
    let harness = &fixture.harness;
    let (agent, command_id) = pending_startup_command(&fixture, "failed-open").await;
    let candidate = fixture.candidate(&agent.id).await;
    let operation = fixture.lease(&agent.id).await;
    assert_eq!(operation.op_kind, MajorOpKind::StartAgent);
    assert_eq!(operation.phase, OpExecPhase::Executing);
    let original = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    receiver.refuse(
        ReceiverEffect::Open,
        AdapterError::Rejected("open refused".into()),
    );
    fixture.run(&candidate).await;
    let failed = harness.stored(&agent.id).await;
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(failed.work.resolved_skills.as_deref(), Some([].as_slice()));
    assert!(failed.failure.is_some());
    assert_eq!(receiver.count(ReceiverEffect::Purge), 1);
    let settled = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.status, AgentResponseStatus::Failed);
    assert_eq!(settled.receipt, original.receipt);
    assert!(settled.work.failure.is_some());
    assert!(settled.work.dispatch.is_none());
    assert!(settled.work.lease.is_none());
    assert!(settled.work.deferred_attempts.is_empty());
    assert!(harness.backend.prompt_acceptances().is_empty());
    let replay = harness
        .store
        .admit_agent(AgentAdmission {
            binding: None,
            created_by: None,
            owner: agent.owner.clone(),
            workspace_id: agent.workspace_id.clone(),
            agent_id: AgentId::generate(),
            worktree_id: WorktreeId::generate(),
            profile: agent.profile.clone(),
            capabilities: agent.capabilities.clone(),
            title: None,
            first_message: Some(
                FirstMessageRecord::new(&agent.creation_key, STARTUP_PROMPT, &agent.created_at)
                    .unwrap(),
            ),
            origin: agent.origin.clone(),
            creation_key: agent.creation_key.clone(),
            event_at: agent.created_at.clone(),
        })
        .await
        .unwrap();
    let AgentAdmissionResult::Existing(replay) = replay else {
        panic!("must replay creation")
    };
    assert_eq!(replay.agent, failed);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    assert_eq!(harness.stored(&agent.id).await, failed);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);
    let logs = harness.store.agent_log(&agent.id, 0, 20).await.unwrap();
    assert!(matches!(
        logs.first().unwrap().kind,
        AgentLogKind::Created { .. }
    ));
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Starting,
                    to: AgentStatus::Failed
                }
            ))
            .count(),
        1
    );
    assert!(!logs
        .iter()
        .any(|entry| matches!(entry.kind, AgentLogKind::ConversationOpened { .. })));
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unavailable_open_keeps_the_first_message_queued_until_successful_retry() {
    use super::connection_recovery_cases::RetainedConnectionFixture;
    use super::sdk_conformance_tests::command_worker_for_startup;
    use layer2_core::agent_ownership::AgentPlacementTarget;

    let (scope, receiver) = scoped_receiver().await;
    let connection = RetainedConnectionFixture::from_scope(scope);
    let fixture = &connection.scope;
    let harness = &fixture.harness;
    harness.backend.record_receiver_observations();
    let (agent, command_id) = pending_startup_command(fixture, "retry-open").await;
    let candidate = fixture.candidate(&agent.id).await;
    let original = fixture.lease(&agent.id).await;
    let command = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    receiver.lose_reply(ReceiverEffect::Open);
    fixture.run(&candidate).await;
    let retrying = harness.stored(&agent.id).await;
    assert_eq!(retrying.status, AgentStatus::Starting);
    assert_eq!(
        harness
            .store
            .get_command(&command_id)
            .await
            .unwrap()
            .unwrap(),
        command
    );
    assert!(harness.backend.prompt_acceptances().is_empty());
    let pending = fixture.lease(&agent.id).await;
    assert_eq!(pending.op_id, original.op_id);
    assert_eq!(pending.originating_fence(), original.originating_fence());
    assert_eq!(pending.deadline_at_ms, original.deadline_at_ms);
    let until = u64::try_from(pending.lease_until_ms).unwrap();
    let retry_at = (SystemTime::UNIX_EPOCH + Duration::from_millis(until + 20))
        .max(super::ledger_hold_tests::due(&retrying));
    tokio::time::sleep(
        retry_at
            .duration_since(SystemTime::now())
            .unwrap_or_default(),
    )
    .await;
    fixture.run(&candidate).await;
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let released = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(released.receipt, command.receipt);
    assert_eq!(released.status, AgentResponseStatus::Queued);
    assert!(released.work.dispatch.is_none());
    let requests: Vec<_> = receiver
        .mutations()
        .iter()
        .filter_map(|request| match request {
            layer3_adapter::hosted::HostedMutation::OpenComplete(_) => {
                Some(super::ledger_hold_tests::request_identity(request))
            }
            _ => None,
        })
        .collect();
    let [first, second] = requests.as_slice() else {
        panic!("expected Open and its replay")
    };
    assert!(second.0 > first.0);
    assert_eq!((&second.1, &second.2), (&first.1, &first.2));
    let slot = AgentSlot::new(agent.id.as_str());
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(
        runtime.agents.get(&slot).map(|session| session.to_string()),
        ready.conversation.conversation_id
    );
    assert_eq!(connection.reconcile().await.unwrap(), 1);
    let owner = fixture
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    for holder in ["first-command", "first-command-restart"] {
        let worker = command_worker_for_startup(harness, holder).await;
        owner
            .run(worker.run_scheduled(&command_id))
            .await
            .unwrap()
            .unwrap();
    }
    let dispatched = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(dispatched.receipt, command.receipt);
    let dispatch = dispatched.work.dispatch.unwrap();
    assert_eq!(
        dispatch.runtime_generation,
        ready.conversation.runtime_generation.unwrap()
    );
    assert_eq!(harness.backend.prompt_acceptances().len(), 1);
    fixture.database.drop().await.unwrap();
}

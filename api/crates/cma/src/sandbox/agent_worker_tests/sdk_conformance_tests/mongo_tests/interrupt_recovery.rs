//! End-to-end segmented-log Interrupt recovery and bounded deadline proof with
//! production RecoveryReconnect installed on AgentWorker and loss handler.
use super::super::cancellation_tests::submit_cancel;
use super::*;
use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;
use crate::sandbox::live_agents::OnDemandAttachments;
use crate::store::agent_capacity_recovery::RecoveryService;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, WorkScope, PROTOCOL_VERSION};
use layer2_core::ids::AgentCommandId;
use layer2_core::resource_access::ResourceAccessService;
use layer2_core::sandbox::store::AgentLogPublicationIdentity;

struct Recovery {
    coordinator: Arc<OwnershipCoordinator>,
    demand: Arc<OnDemandAttachments>,
}

impl Recovery {
    async fn assert_pending(&self, harness: &Harness<MongoSandboxStore>, working: &Agent) {
        use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;
        let current = harness.stored(&working.id).await;
        assert_eq!(&current, working);
        assert!(self.demand.is_requested(&working.id));
        assert!(!harness
            .registry
            .target_is_attached(&Harness::target(working)));
        let candidate = AgentConnectionRecoveryCandidate::from_agent(&current).unwrap();
        assert!(candidate.recovery_eligible && candidate.active_work);
    }

    async fn reattach(&self, harness: &Harness<MongoSandboxStore>, working: &Agent) {
        let buckets = [layer2_core::sandbox_shard_id(working.sandbox_id.as_str())];
        let scope = WorkScope {
            member_instance_id: &self.coordinator.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: 1,
        };
        let count = harness
            .worker
            .reconcile_connections_in(SystemTime::now(), &scope)
            .await
            .unwrap();
        assert_eq!(count, 1);
        assert!(!self.demand.is_requested(&working.id));
        let attached = harness.stored(&working.id).await;
        assert_eq!(attached.status, AgentStatus::Working);
        assert_eq!(
            attached.conversation.active_turn,
            working.conversation.active_turn
        );
        assert!(attached.work.is_settled());
        assert!(harness
            .registry
            .target_is_attached(&Harness::target(working)));
    }
}

fn ownership_member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://loopback.fixture".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 8,
    }
}

async fn setup_working_segmented(
    client: &Client,
    name: &str,
    key: &str,
    probe: Arc<runtime_tests::RuntimeProbe>,
) -> (
    Harness<MongoSandboxStore>,
    Recovery,
    Agent,
    Router,
    Arc<AgentCommandWorker>,
    AdmittedAgentCommand,
    u64,
) {
    let store = Arc::new(
        MongoSandboxStore::open(client, name)
            .await
            .unwrap()
            .with_segment_adoption_enabled(true)
            .enable_agent_ownership("interrupt-manager".into())
            .await
            .unwrap(),
    );
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        ownership_member("interrupt-manager"),
    )
    .await
    .unwrap();
    let mut harness = Harness::with_store_services_home(
        store.clone(),
        Arc::new(EmptyAgentSkillResolver),
        1,
        None,
        true,
    )
    .await;
    harness.now = SystemTime::now();
    // Fresh registry so AgentWorker installs its DurableAgentConnectionLossHandler
    // wired to production RecoveryReconnect (OnceLock is set once per registry).
    harness.registry = Arc::new(LiveAgentRegistry::default());
    harness.registry.install_ownership(coordinator.clone());
    let demand = Arc::new(OnDemandAttachments::new(Arc::default()));
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), harness.registry.clone()),
        },
        AgentWorkerConfig::new(&coordinator.instance_id, DEPLOYMENT_ID)
            .with_lazy_idle_attachments(demand.clone())
            .with_ownership(Some(coordinator.clone())),
    );
    harness
        .worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: harness.worker.mongo_controls(store.clone()),
                connections: harness.worker.scoped_connections(store.clone()),
            },
            store.scoped_agent_startup_writes().unwrap(),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    let authority = Arc::new(super::super::v2_tests::Authority(
        harness.workspace.owner.clone(),
    ));
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority));
    let recovery = Arc::new(RecoveryService::new(store.as_ref().clone(), access));
    let _commands = harness.worker.clone().capacity_recovery_commands(recovery);

    let admitted = harness.admit(key, vec![]).await;
    let ready = harness.drive_ready(&admitted.id).await;
    let owner = coordinator
        .local(&admitted.id)
        .await
        .expect("startup owns the attached receiver");
    crate::store::skill_result_test_support::enable_segments(&harness.store, &ready).await;
    owner
        .run(harness.store.append_agent_log_keyed(
            &ready.id,
            &AgentLogPublicationIdentity {
                key: format!("adopt-{key}"),
                fingerprint: [19; 32],
                appended_at: layer2_core::now_rfc3339(),
            },
            AgentLogKind::AvailableCommandsSet { commands: vec![] },
        ))
        .await
        .unwrap()
        .unwrap();
    crate::store::skill_result_test_support::assert_format(&harness.store, &ready.id, true).await;

    let (router, worker) =
        conversation_router_with_probe(&harness, Some(probe), "interrupt-recovery-worker").await;
    let worker = worker.with_ownership(Some(coordinator.clone()));
    let router = authenticated(router, &harness);

    let posting = router.clone();
    let req = Route::ResponsesV2.request(&ready.id, "Run until interrupted.");
    let pending = tokio::spawn(async move { posting.oneshot(req).await.unwrap() });
    let source = commands(&harness.store, 1).await.remove(0);
    worker
        .run_one(&source.receipt.envelope.command_id)
        .await
        .unwrap();
    let response = tokio::time::timeout(Duration::from_secs(10), pending)
        .await
        .unwrap()
        .unwrap();
    receipt_headers(&response, &source);
    drop(response);

    let working = harness.stored(&ready.id).await;
    assert_eq!(working.status, AgentStatus::Working);
    let turn = working.conversation.active_turn.expect("active turn");
    harness.registry.detach_owner(&owner.token);
    assert!(
        !harness
            .registry
            .target_is_attached(&Harness::target(&working)),
        "receiver must be missing before Interrupt runs"
    );
    assert!(!demand.is_requested(&working.id));
    (
        harness,
        Recovery {
            coordinator,
            demand,
        },
        working,
        router,
        worker,
        source,
        turn,
    )
}

async fn submit_cancel_control(
    router: &Router,
    agent: &Agent,
    response_id: &layer2_core::ids::AgentResponseId,
    turn: u64,
) -> AgentCommandId {
    let controls_path = format!(
        "/api/v2/agents/{}/responses/{response_id}/controls",
        agent.id
    );
    let observed: Value = serde_json::from_str(&read(router, &controls_path).await).unwrap();
    assert_eq!(observed["target_active"], true);
    assert_eq!(observed["target"]["turn_sequence"], turn);
    let (status, accepted) = submit_cancel(
        router,
        &controls_path,
        &json!({
            "turn_sequence": turn,
            "expected_agent_revision": observed["agent_revision"],
            "command": {"type": "cancel"},
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    AgentCommandId(
        accepted["control"]["receipt"]["command_id"]
            .as_str()
            .unwrap()
            .into(),
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn segmented_interrupt_recovers_missing_receiver_and_cancels_exact_target_turn() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("test Mongo replica URI");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_4938_recover_{}", AgentId::generate());
    let result = std::panic::AssertUnwindSafe(async {
        let probe = runtime_tests::RuntimeProbe::interruptible();
        let (harness, recovery, working, router, worker, source, turn) =
            setup_working_segmented(&client, &name, "4938-recover", probe.clone()).await;
        let source_id = &source.receipt.envelope.command_id;
        let response_id = source.receipt.response_id.as_ref().unwrap();
        let control_id = submit_cancel_control(&router, &working, response_id, turn).await;

        // An unresolved command wakes reconciliation without rewriting the Agent.
        let delay = worker.run_scheduled(&control_id).await.unwrap();
        assert!(delay >= Duration::from_millis(500) && delay <= Duration::from_secs(1));
        let pending_control = harness
            .store
            .get_command(&control_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pending_control.status, AgentResponseStatus::Queued);
        assert!(pending_control.work.dispatch.is_none());
        assert!(pending_control.work.lease.is_none());
        recovery.assert_pending(&harness, &working).await;
        assert_eq!(
            probe.inputs().len(),
            1,
            "Cancel must not dispatch before reattach"
        );

        recovery.reattach(&harness, &working).await;

        // Re-running Interrupt revalidates the exact target turn and sends Cancel.
        worker.run_scheduled(&control_id).await.unwrap();
        let delivered = harness
            .store
            .get_command(&control_id)
            .await
            .unwrap()
            .unwrap();
        // Transport delivery alone cannot complete the targeted Interrupt.
        assert_eq!(delivered.status, AgentResponseStatus::InProgress);
        assert_eq!(
            delivered.work.dispatch.as_ref().map(|d| d.turn_sequence),
            Some(turn)
        );
        let writes = probe.inputs();
        assert_eq!(writes.len(), 2);
        assert!(matches!(writes[1].1, ConversationInput::Cancel));

        // Runtime confirmation transitions the turn to Interrupted / Ready.
        probe.release_reply();
        let response_path = format!("/api/v2/responses/{response_id}");
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let body: Value =
                    serde_json::from_str(&read(&router, &response_path).await).unwrap();
                if body["status"] == "incomplete" {
                    assert_eq!(body["incomplete_details"]["reason"], "interrupted");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("runtime confirms cancellation");
        let completed = harness
            .store
            .get_command(&control_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(completed.status, AgentResponseStatus::Completed);
        assert_eq!(completed.work.dispatch, delivered.work.dispatch);
        assert!(completed.work.lease.is_none());
        assert_eq!(probe.inputs().len(), 2);
        worker.run_scheduled(source_id).await.unwrap();
        let done_agent = harness.stored(&working.id).await;
        assert_eq!(done_agent.status, AgentStatus::Ready);
        assert_eq!(done_agent.conversation.active_turn, None);
        let logs = harness.store.agent_log(&working.id, 0, 100).await.unwrap();
        assert_eq!(
            logs.iter()
                .filter(|entry| entry.kind
                    == AgentLogKind::TurnInterrupted {
                        turn_sequence: turn
                    })
                .count(),
            1
        );
        crate::store::skill_result_test_support::assert_format(&harness.store, &working.id, true)
            .await;
    })
    .catch_unwind()
    .await;
    client.database(&name).drop().await.unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn segmented_interrupt_revalidates_target_turn_when_receiver_returns_after_turn_change() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("test Mongo replica URI");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_4938_turn_changed_{}", AgentId::generate());
    let result = std::panic::AssertUnwindSafe(async {
        let probe = runtime_tests::RuntimeProbe::gated();
        let (harness, recovery, working, router, worker, source, turn_1) =
            setup_working_segmented(&client, &name, "4938-turn-change", probe.clone()).await;
        let response_id = source.receipt.response_id.as_ref().unwrap();
        let control_id = submit_cancel_control(&router, &working, response_id, turn_1).await;

        worker.run_scheduled(&control_id).await.unwrap();
        recovery.assert_pending(&harness, &working).await;
        recovery.reattach(&harness, &working).await;

        // Turn 1 completes and a new Turn 2 starts before Interrupt dispatches.
        probe.release_reply();
        let response_path = format!("/api/v2/responses/{response_id}");
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let body: Value =
                    serde_json::from_str(&read(&router, &response_path).await).unwrap();
                if body["status"] == "completed" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("turn 1 completes cleanly before turn 2");
        worker
            .run_scheduled(&source.receipt.envelope.command_id)
            .await
            .unwrap();
        // Start a real Turn 2 directly on the reattached Runtime so active_turn advances
        // while the older Interrupt targeting Turn 1 is still queued.
        let caller = layer2_core::Caller::new(
            harness.workspace.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let owner = recovery.coordinator.local(&working.id).await.unwrap();
        let outcome = owner
            .run(
                AgentOperationService::new(harness.store.clone(), harness.registry.clone())
                    .send_message(&caller, &working.id, "Second turn after recovery.".into()),
            )
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            outcome,
            cma_conversation_service::AgentMessageOutcome::Dispatched(_)
        ));
        let turn_2 = harness
            .stored(&working.id)
            .await
            .conversation
            .active_turn
            .expect("turn 2 active");
        assert!(turn_2 > turn_1);

        // Revalidation refuses Interrupt with TargetTurnChanged without cancelling Turn 2.
        worker.run_scheduled(&control_id).await.unwrap();
        let rejected = harness
            .store
            .get_command(&control_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rejected.status, AgentResponseStatus::Failed);
        assert_eq!(
            rejected.work.failure.as_ref().map(|f| f.code),
            Some(CommandFailureCode::TargetTurnChanged)
        );
        assert!(rejected.work.dispatch.is_none());
        assert_eq!(
            probe.inputs().len(),
            1,
            "stale Interrupt must never send Cancel to Turn 2"
        );
        assert!(probe
            .inputs()
            .iter()
            .all(|(_, input)| !matches!(input, ConversationInput::Cancel)));
        let status_body: Value =
            serde_json::from_str(&read(&router, &format!("/api/v2/commands/{control_id}")).await)
                .unwrap();
        assert_eq!(status_body["status"], "failed");
        assert_eq!(status_body["failure"], "target_turn_changed");
        assert_eq!(
            harness.stored(&working.id).await.conversation.active_turn,
            Some(turn_2)
        );
    })
    .catch_unwind()
    .await;
    client.database(&name).drop().await.unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn segmented_interrupt_exposes_queue_timeout_and_pending_recovery_when_receiver_stays_absent()
{
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("test Mongo replica URI");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_4938_deadline_{}", AgentId::generate());
    let result = std::panic::AssertUnwindSafe(async {
        let probe = runtime_tests::RuntimeProbe::interruptible();
        let (harness, recovery, working, router, worker, source, turn) =
            setup_working_segmented(&client, &name, "4938-deadline", probe.clone()).await;
        let response_id = source.receipt.response_id.as_ref().unwrap();
        let control_id = submit_cancel_control(&router, &working, response_id, turn).await;

        let delay = worker.run_scheduled(&control_id).await.unwrap();
        assert!(delay >= Duration::from_millis(500) && delay <= Duration::from_secs(1));
        recovery.assert_pending(&harness, &working).await;

        // Simulate receiver remaining absent through the command's queue_deadline.
        let expired_admitted = rfc3339_at(SystemTime::now() - Duration::from_secs(10));
        let expired_deadline = rfc3339_at(SystemTime::now() - Duration::from_secs(1));
        let updated = client
            .database(&name)
            .collection::<mongodb::bson::Document>("agent_commands")
            .update_one(
                doc! {"_id": control_id.as_str()},
                doc! {"$set": {
                    "queue_deadline": &expired_deadline,
                    "record.queue_deadline": &expired_deadline,
                    "turn_cancel.deadline": &expired_deadline,
                    "record.receipt.admitted_at": &expired_admitted,
                }},
            )
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);

        // At queue_deadline, the undispatched Interrupt fails visibly with QueueTimeout.
        let after_delay = worker.run_scheduled(&control_id).await.unwrap();
        assert_eq!(after_delay, Duration::ZERO);

        let failed = harness
            .store
            .get_command(&control_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(failed.status, AgentResponseStatus::Failed);
        assert_eq!(
            failed.work.failure.as_ref().map(|f| f.code),
            Some(CommandFailureCode::QueueTimeout)
        );
        assert!(failed.work.dispatch.is_none());
        assert!(failed.work.lease.is_none());

        // Public command status exposes the failed undispatched Interrupt.
        let cmd_view: Value =
            serde_json::from_str(&read(&router, &format!("/api/v2/commands/{control_id}")).await)
                .unwrap();
        assert_eq!(cmd_view["status"], "failed");
        assert_eq!(cmd_view["failure"], "queue_timeout");
        assert!(cmd_view["turn_sequence"].is_null());
        assert!(cmd_view["delivery"].is_null());

        // The target remains live and eligible for reconnection after command expiry.
        let resp_view: Value =
            serde_json::from_str(&read(&router, &format!("/api/v2/responses/{response_id}")).await)
                .unwrap();
        assert_eq!(resp_view["status"], "in_progress");
        assert!(resp_view["incomplete_details"].is_null());

        recovery.assert_pending(&harness, &working).await;
        assert_eq!(
            probe.inputs().len(),
            1,
            "no Cancel dispatched while receiver absent"
        );
        let logs = harness.store.agent_log(&working.id, 0, 100).await.unwrap();
        assert!(!logs.iter().any(|entry| matches!(
            entry.kind,
            AgentLogKind::TurnInterrupted { .. }
                | AgentLogKind::TurnCompleted { .. }
                | AgentLogKind::TurnFailed { .. }
        )));
    })
    .catch_unwind()
    .await;
    client.database(&name).drop().await.unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

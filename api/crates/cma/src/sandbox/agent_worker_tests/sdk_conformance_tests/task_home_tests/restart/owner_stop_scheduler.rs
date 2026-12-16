use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::projections::UnavailableSandboxResources;
use crate::sandbox::agent_process_proof::RestartObservation;
use crate::sandbox::agent_scheduler::AgentScheduler;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::sdk_conformance_tests::cross_interface_tests::authenticated;
use crate::sandbox::lifecycle_failure::{CauseClass, LifecycleAttempt, Origin, Phase};
use crate::store::budget_test_fixture::OwnerStopBudgetFixture;
use axum::body::{to_bytes, Body};
use axum::http::Request;
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, OwnershipCoordinator,
    PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{AgentReadService, AgentRestartService, AgentService};
use layer2_core::Caller;
use mongodb::bson::doc;
use tokio::sync::{watch, Notify};
use tower::ServiceExt;

#[derive(Clone, Copy)]
pub(super) enum Fault {
    OwnershipConflict,
    LostCommitReply,
}

pub(super) async fn register(
    store: &MongoSandboxStore,
    instance: &str,
) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: instance.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://loopback.fixture".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap()
}

pub(super) fn serve(tasks: &mut tokio::task::JoinSet<()>, coordinator: Arc<OwnershipCoordinator>) {
    tasks.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(
            layer2_core::agent_ownership::HEARTBEAT_INTERVAL_MS,
        ));
        loop {
            tick.tick().await;
            coordinator.maintain().await.unwrap();
        }
    });
}

pub(super) async fn finish_serving(mut tasks: tokio::task::JoinSet<()>) {
    tasks.abort_all();
    assert!(tasks.join_next().await.unwrap().unwrap_err().is_cancelled());
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn exercise(
    database: (&mongodb::Client, &mongodb::Database),
    harness: &Harness<MongoSandboxStore>,
    working: &Agent,
    caller: &Caller,
    sandbox: &Sandbox,
    coordinator: &Arc<OwnershipCoordinator>,
    runtime_boundary: &RuntimeBoundary,
    budget: &OwnerStopBudgetFixture,
    fault: Fault,
) {
    let (client, database) = database;
    let peer = Arc::new(
        MongoSandboxStore::open(client, database.name())
            .await
            .unwrap()
            .enable_agent_ownership("stop-ingress".into())
            .await
            .unwrap(),
    );
    let ingress = register(&peer, "stop-ingress").await;
    let peer_registry = Arc::new(LiveAgentRegistry::default());
    peer_registry.install_ownership(ingress.clone());
    let reads = AgentReadService::new(peer.clone(), Arc::new(UnavailableSandboxResources));
    let agents = AgentService::new(
        peer.clone(),
        Arc::new(InMemoryProfileStore::default()),
        peer_registry.clone(),
        Default::default(),
    );
    let operations = AgentOperationService::new(peer.clone(), peer_registry);
    let operation_store = Arc::new(
        crate::store::MongoOperationStore::open_for_test(client, database.name())
            .await
            .unwrap(),
    );
    let restart = AgentRestartService::new(
        peer.clone(),
        Arc::new(RestartObservation {
            store: peer.clone(),
        }),
    );
    let router = authenticated(
        layer1_public::rest::agent_router(
            layer1_public::rest::AgentRoutesState::new(
                layer1_public::agent_page::AgentPageOrigin::new("http://localhost").unwrap(),
                agents,
                reads,
                operations,
                operation_store,
            )
            .with_owner_agent_restart(restart),
        ),
        harness,
    );
    assert!(coordinator.local(&working.id).await.is_some());
    assert!(ingress.local(&working.id).await.is_none());
    // A concurrent writer on another store can hold the Agent row without
    // advancing its revision, as an admission fence does.
    let mut writer = client.start_session().await.unwrap();
    writer.start_transaction().await.unwrap();
    database
        .collection::<mongodb::bson::Document>("agents")
        .update_one(
            doc! {"_id": working.id.as_str()},
            doc! {"$inc": {"agent_command_admission_fence": 1_i64}},
        )
        .session(&mut writer)
        .await
        .unwrap();
    let stop = request(&router, &working.id, "stop", "stop-on-peer");
    tokio::pin!(stop);
    tokio::select! {
        response = &mut stop => panic!("Stop returned {} while the Agent row was locked", response.status()),
        _ = tokio::time::sleep(Duration::from_millis(300)) => {}
    }
    budget.assert_held(&harness.store).await;
    writer.commit_transaction().await.unwrap();
    let stop = tokio::time::timeout(Duration::from_secs(5), stop)
        .await
        .expect("Stop must settle after the competing writer commits");
    assert_eq!(stop.status(), StatusCode::ACCEPTED);
    let pending = harness.stored(&working.id).await;
    assert_eq!(pending.status, AgentStatus::Stopping);
    let admitted = pending.operation_lease().expect("owner Stop lease");
    assert_eq!(admitted.op_kind, MajorOpKind::StopAgent);
    assert_eq!(pending.requested_stop_reason, Some(AgentStopReason::Owner));

    assert!(pending.conversation.active_turn.is_none());
    let history = peer
        .agent_log(&working.id, working.conversation.last_seq, 100)
        .await
        .unwrap();
    let interrupted = AgentLogKind::TurnInterrupted {
        turn_sequence: working.conversation.active_turn.unwrap(),
    };
    assert!(history.iter().any(|entry| entry.kind == interrupted));
    budget.assert_settled_once(&harness.store).await;
    let routing = fixture_routing(&coordinator.instance_id);
    fail_first_publication(database, harness, &pending, admitted, fault, &routing).await;
    runtime_boundary.assert_stopped(&harness.runtime, sandbox, working);
    budget.assert_settled_once(&harness.store).await;

    let mut maintenance = tokio::task::JoinSet::new();
    serve(&mut maintenance, coordinator.clone());

    let (shutdown, signal) = watch::channel(false);
    let scheduler = AgentScheduler::new(
        harness.worker.clone(),
        harness.store.agent_admitted.clone(),
        routing,
    )
    .with_event_driven_reconciliation(Arc::new(Notify::new()), true)
    .spawn(signal);
    let stopped = wait_for(harness, &working.id, AgentStatus::Stopped).await;
    assert!(stopped.operation_lease().is_none());
    assert!(stopped.conversation.active_turn.is_none());
    budget.assert_settled_once(&harness.store).await;
    let retained = harness
        .store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.status, SandboxStatus::Active);
    assert_eq!(retained.runtime, sandbox.runtime);
    assert_eq!(retained.lifecycle.home, sandbox.lifecycle.home);
    let evidence = peer
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .expect("the peer sees the durable owner Stop acknowledgement");
    assert_eq!(evidence.stop.agent_id, working.id);
    assert_eq!(evidence.stop.workspace_id, working.workspace_id);
    assert_eq!(evidence.stop.operation_id, admitted.op_id);
    assert_eq!(
        evidence.stop.originating_fence,
        admitted.originating_fence()
    );
    assert_eq!(evidence.worktree_id, working.worktree_id);
    assert_eq!(
        Some(evidence.conversation_id.as_str()),
        working.conversation.conversation_id.as_deref()
    );

    runtime_boundary
        .restart_supported
        .store(true, Ordering::SeqCst);
    let restart = request(&router, &working.id, "restart", "restart-on-peer").await;
    assert_eq!(restart.status(), StatusCode::ACCEPTED);
    let replay = request(&router, &working.id, "restart", "restart-on-peer").await;
    assert_eq!(replay.status(), StatusCode::ACCEPTED);
    assert_eq!(
        to_bytes(restart.into_body(), 4096).await.unwrap(),
        to_bytes(replay.into_body(), 4096).await.unwrap()
    );

    let resumed = wait_for(harness, &working.id, AgentStatus::Ready).await;
    runtime_boundary.wait_for_restart_replay().await;
    assert_eq!(resumed.sandbox_id, working.sandbox_id);
    assert_eq!(resumed.worktree_id, working.worktree_id);
    assert_eq!(
        resumed.conversation.conversation_id,
        working.conversation.conversation_id
    );
    let retained = harness
        .store
        .get_sandbox(&resumed.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.lifecycle.home, sandbox.lifecycle.home);
    let authority = coordinator.local(&resumed.id).await.unwrap();
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    authority
        .run(operations.send_message(
            caller,
            &resumed.id,
            "Continue the retained conversation".into(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        harness.stored(&resumed.id).await.status,
        AgentStatus::Working
    );
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
    finish_serving(maintenance).await;
    budget.assert_settled_once(&harness.store).await;

    let stops = runtime_boundary.stop_receipts.lock().unwrap();
    let (first, replays) = stops.split_first().unwrap();
    let expected_replays = match fault {
        Fault::OwnershipConflict => std::slice::from_ref(first),
        Fault::LostCommitReply => &[],
    };
    assert_eq!(replays, expected_replays);
}

fn fixture_routing(member: &str) -> DispatchRouting {
    let now = tokio::time::Instant::now();
    let (router, routing) = DispatchRouting::standalone(member.to_owned());
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: member.to_owned(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://loopback.fixture".into(),
                        expires_at_ms: 60_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 8,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(60),
            }),
            now,
        )
        .unwrap();
    routing
}

async fn fail_first_publication(
    database: &mongodb::Database,
    harness: &Harness<MongoSandboxStore>,
    pending: &Agent,
    admitted: &ActiveOpLease,
    fault: Fault,
    routing: &DispatchRouting,
) {
    let now = SystemTime::now();
    let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let candidate = harness
        .worker
        .due_work_in(now, 8, &scope)
        .await
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.id == pending.id)
        .expect("the admitted owner Stop is discoverable");
    let (mode, mut data) = match fault {
        // The claim fences the same member before settlement does.
        Fault::OwnershipConflict => (
            mongodb::bson::Bson::from(doc! {"skip": 1_i32}),
            doc! {
                "failCommands": ["update"], "namespace": format!("{}.cma_agent_manager_members", database.name()),
                "errorCode": 112_i32, "errorLabels": Vec::<String>::new(),
            },
        ),
        // Let the claim commit before losing the Stop settlement reply.
        Fault::LostCommitReply => (
            mongodb::bson::Bson::from(doc! {"skip": 1_i32}),
            doc! {
                "failCommands": ["commitTransaction"],
                "writeConcernError": {"code": 64_i32, "errmsg": "fixture lost commit acknowledgement"},
                "errorLabels": ["UnknownTransactionCommitResult"],
            },
        ),
    };
    let admitted_history = harness.store.agent_log(&pending.id, 0, 100).await.unwrap();
    data.insert("appName", database.name());
    let admin = database.client().database("admin");
    let armed = admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": mode, "data": data})
        .await
        .unwrap();
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&pending.id));
    let result = tokio::time::timeout(
        Duration::from_secs(15),
        harness
            .worker
            .run_scheduled_outcome_in(&candidate, now, &attempt, routing),
    )
    .await;
    let disarmed = admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let count = |response: &mongodb::bson::Document| {
        response
            .get_i64("count")
            .or_else(|_| response.get_i32("count").map(i64::from))
            .unwrap()
    };
    assert!(
        count(&disarmed) > count(&armed),
        "the scoped Stop encountered the injected fault"
    );
    let result = result.expect("bounded scoped Stop attempt");
    let persisted = harness.stored(&pending.id).await;
    match fault {
        Fault::OwnershipConflict => {
            let failure = result.expect_err("the Stop settlement ownership write must fail");
            assert_eq!(failure.observation.phase, Phase::Execution);
            assert_eq!(failure.observation.origin, Origin::Execute);
            assert_eq!(
                failure.observation.cause_class,
                CauseClass::StoreUnavailable
            );
            let incumbent = persisted
                .operation_lease()
                .expect("the claimed Stop lease survives");
            assert_eq!(incumbent.op_id, admitted.op_id);
            assert_eq!(incumbent.op_kind, admitted.op_kind);
            assert_eq!(incumbent.op_fence, admitted.op_fence);
            assert_eq!(incumbent.originating_fence(), admitted.originating_fence());
            assert_eq!(incumbent.deadline_at_ms, admitted.deadline_at_ms);
            assert_eq!(incumbent.phase, admitted.phase);
            assert_eq!(incumbent.owner_member, scope.member_instance_id);
            assert!(incumbent.lease_until_ms > admitted.lease_until_ms);
            let mut claimed = pending.clone();
            claimed.hydrate_operation_lease(Some(incumbent.clone()));
            assert_eq!(persisted, claimed);
            assert_eq!(
                harness.store.agent_log(&pending.id, 0, 100).await.unwrap(),
                admitted_history,
                "the aborted settlement preserves the admitted turn history"
            );
        }
        Fault::LostCommitReply => {
            assert!(matches!(result, Ok(ScheduleOutcome::Completed)));
            assert_eq!(persisted.status, AgentStatus::Stopped);
            assert!(persisted.operation_lease().is_none());
        }
    }
}

async fn request(router: &Router, id: &AgentId, action: &str, key: &str) -> Response {
    router
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/agents/{id}/{action}"))
                .header(
                    "authorization",
                    crate::sandbox::agent_worker_tests::sdk_conformance_tests::TEST_BEARER,
                )
                .header("content-type", "application/json")
                .header("idempotency-key", key)
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn wait_for(
    harness: &Harness<MongoSandboxStore>,
    id: &AgentId,
    expected: AgentStatus,
) -> Agent {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(40);
    loop {
        let agent = harness.stored(id).await;
        if agent.status == expected {
            return agent;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "expected {expected:?}, got {:?} at {:?}",
            agent.status,
            agent
                .operation_lease()
                .map(|lease| (lease.op_kind, lease.op_fence, lease.phase))
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

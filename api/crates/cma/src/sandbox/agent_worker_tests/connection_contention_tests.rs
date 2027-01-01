//! Exercise normal worker reconnection after a definitively aborted publication.
use super::first_message_contention_tests::scoped_startup::Fixture;
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::agent_scheduler::AgentScheduler;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::live_agents::LiveAgentRegistryError;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::AgentOperationDelivery;
use mongodb::bson::doc;
use tokio::sync::{watch, Notify};

// These fixtures run only the Agent worker. A missed wake or a retry can
// outlast the member lease, so keep the owner live as the manager would.
pub(super) async fn with_heartbeat<T>(
    coordinator: &layer2_core::agent_ownership::OwnershipCoordinator,
    work: impl std::future::Future<Output = T>,
) -> T {
    // The worker can hold the member row needed by a heartbeat. Keep polling
    // the transaction while maintenance waits for that row.
    let maintenance = async {
        let mut heartbeat = tokio::time::interval(Duration::from_millis(
            layer2_core::agent_ownership::HEARTBEAT_INTERVAL_MS,
        ));
        loop {
            heartbeat.tick().await;
            coordinator.maintain().await.unwrap();
        }
    };
    tokio::select! {
        result = work => result,
        _ = maintenance => unreachable!(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn idle_due_work_discovery_wake_reaches_mongo_before_fallback() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let fixture = Fixture::new(client).await;
    let harness = &fixture.harness;
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let discoveries = metrics::counter!(
        "cma_worker_discovery_total",
        "worker" => "agent",
        "outcome" => "ok"
    );
    // Register the series before the scheduler starts.
    discoveries.absolute(0);
    let wait_for_scan = |count: u64| {
        let metrics = metrics.clone();
        async move {
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if metrics.render().lines().any(|line| {
                        line.starts_with("cma_worker_discovery_total{")
                            && line.contains("worker=\"agent\"")
                            && line.contains("outcome=\"ok\"")
                            && line.rsplit_once(' ').is_some_and(|(_, value)| {
                                value.parse::<u64>().is_ok_and(|value| value >= count)
                            })
                    }) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("successful Agent discovery");
        }
    };
    let (shutdown, signal) = watch::channel(false);
    let scheduler = AgentScheduler::new(
        harness.worker.clone(),
        harness.store.agent_admitted.clone(),
        DispatchRouting::fixture(),
    )
    .spawn(signal);
    wait_for_scan(1).await;
    let agent = harness.admit("due-work-wake", vec![]).await;
    let committed = tokio::time::Instant::now();
    wait_for_scan(2).await;
    println!(
        "DUE_DISCOVERY wake_ms={:.3}",
        committed.elapsed().as_secs_f64() * 1e3
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let stored = harness.stored(&agent.id).await;
            if stored.status == AgentStatus::Ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("Agent scheduler advanced the admitted work");
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn idle_reconciliation_pacing_recovers_the_same_connection_with_and_without_a_wake() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    // Allow two seconds for the store after the 3s or 5s scheduled scan.
    // A wake must recover before either periodic scan.
    for (paced, wake, limit) in [(false, false, 5), (true, false, 7), (true, true, 3)] {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let metrics = recorder.handle();
        let _recording = metrics::set_default_local_recorder(&recorder);
        let fixture = Fixture::new(client.clone()).await;
        let harness = &fixture.harness;
        let admitted = harness.admit("connection-recovery", vec![]).await;
        fixture.run_startup(&admitted.id).await;
        let agent = harness.stored(&admitted.id).await;
        assert_eq!(agent.status, AgentStatus::Ready);
        let authority = fixture.authority(&agent).await;
        let target = Harness::target(&agent);
        let history = harness.store.agent_log(&agent.id, 0, 100).await.unwrap();
        let parent_ready = Arc::new(Notify::new());
        let (shutdown, signal) = watch::channel(false);
        let scheduler = AgentScheduler::new(
            harness.worker.clone(),
            Arc::new(Notify::new()),
            DispatchRouting::fixture(),
        )
        .with_event_driven_reconciliation(parent_ready.clone(), false)
        .with_idle_reconciliation_pacing(paced)
        .spawn(signal);
        // Start immediately after the first successful sweep. A missed wake
        // then exercises the full healthy fallback interval.
        tokio::time::timeout(Duration::from_secs(5), async {
            while !metrics.render().lines().any(|line| {
                line.starts_with("cma_background_attempts_total{")
                    && line.contains("work=\"agent_reconciliation\"")
                    && line.contains("outcome=\"complete\"")
            }) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("initial reconciliation completed");
        assert!(harness.registry.resolve(&target).is_some());
        let started = tokio::time::Instant::now();
        harness.registry.detach_owner(&authority.token);
        assert!(harness.registry.resolve(&target).is_none());
        if wake {
            parent_ready.notify_waiters();
        }
        tokio::time::timeout(
            Duration::from_secs(limit),
            with_heartbeat(&fixture.coordinator, async {
                while harness.registry.resolve(&target).is_none() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }),
        )
        .await
        .expect("original conversation reattached");
        let elapsed_ms = started.elapsed().as_millis();
        shutdown.send(true).unwrap();
        scheduler.await.unwrap();
        let recovered = harness.stored(&agent.id).await;
        assert_eq!(recovered.status, AgentStatus::Ready);
        assert!(recovered.operation_lease().is_none());
        assert_eq!(Harness::target(&recovered), target);
        assert!(harness
            .store
            .agent_log(&agent.id, 0, 100)
            .await
            .unwrap()
            .starts_with(&history));
        println!("IDLE_RECONCILIATION paced={paced} parent_wake={wake} reconnect_ms={elapsed_ms}");
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at disposable replica set"]
async fn connection_contention_recovers_through_normal_worker_and_sends_input_once() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = format!(
        "cma-connection-contention-{}",
        uuid::Uuid::new_v4().simple()
    );
    let admin = mongodb::Client::with_uri_str(&uri)
        .await
        .unwrap()
        .database("admin");
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let fixture = Fixture::new(mongodb::Client::with_options(options).unwrap()).await;
    let harness = &fixture.harness;
    let agent = harness
        .admit_with_first_message("connection-conflict", vec![], Some("Run exactly once"))
        .await;
    let original_command = fixture.command(&agent).await.unwrap();
    let id = AgentCommandId(original_command.get_str("_id").unwrap().to_owned());
    let admitted = fixture.admitted_lease(&agent.id).await;
    let key = admitted
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release) = harness
        .backend
        .pause_open_agent_complete_reply(&harness.runtime, key.as_str());
    let failed = tokio::time::timeout(Duration::from_secs(15), async {
        let attempt = fixture.try_run_startup_if_due(&agent.id);
        tokio::pin!(attempt);
        tokio::select! {
            settled = settled => settled.expect("runtime committed the admitted Open"),
            result = &mut attempt => panic!("startup finished before Open reply: {result:?}"),
        }
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 64_i32},
                "data": {"failCommands": ["update"], "appName": &app,
                    "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"]},
            })
            .await
            .unwrap();
        release.send(()).unwrap();
        attempt.await
    })
    .await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(failed.expect("bounded publication attempt").is_err());
    let unpublished = harness.stored(&agent.id).await;
    assert_eq!(unpublished.status, AgentStatus::Starting);
    assert!(unpublished.conversation.conversation_id.is_none());
    let preserved = fixture.admitted_lease(&agent.id).await;
    assert_eq!(preserved.op_id, admitted.op_id);
    assert_eq!(preserved.originating_fence(), admitted.originating_fence());
    assert_eq!(fixture.command(&agent).await.unwrap(), original_command);
    assert!(harness.backend.prompt_acceptances().is_empty());
    let native = harness.backend.snapshot(&harness.runtime).await.unwrap();
    let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
    let conversation = native.agents[&slot].to_string();
    let open_observations = harness.backend.open_agent_complete_observations();
    let [original_open] = open_observations.as_slice() else {
        panic!("expected one Open before recovery")
    };
    assert_eq!(original_open.request.request.rt_op_id, key.as_str());
    let recovered = tokio::time::timeout(
        Duration::from_secs(20),
        with_heartbeat(&fixture.coordinator, async {
            loop {
                if let Some(outcome) = fixture.try_run_startup_if_due(&agent.id).await.unwrap() {
                    if outcome == ScheduleOutcome::Completed {
                        break harness.stored(&agent.id).await;
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }),
    )
    .await
    .expect("normal startup worker recovered the original Open");
    assert_eq!(recovered.status, AgentStatus::Ready);
    assert!(recovered.operation_lease().is_none());
    assert_eq!(
        recovered.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    let open_observations = harness.backend.open_agent_complete_observations();
    assert!(open_observations.iter().all(|open| {
        open.handle == harness.runtime && open.request.request.rt_op_id == key.as_str()
    }));
    let authority = fixture.authority(&recovered).await;
    let target = Harness::target(&recovered);
    let displaced = harness.registry.published_attachment(&target).unwrap();
    harness.registry.detach_owner(&authority.token);
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(fixture.reconcile_connections().await, 1);
    let rebound = harness.registry.published_attachment(&target).unwrap();
    let witness = harness
        .store
        .read_runtime_attachment(&authority.token, None)
        .await
        .unwrap()
        .expect("the durable receiver attachment for the current owner");
    let identity = rebound.identity();
    assert_eq!(identity.agent_id, recovered.id);
    assert_eq!(identity.authority_fence, witness.attachment.authority_fence);
    assert_eq!(
        identity.runtime_generation,
        witness.attachment.conversation_generation
    );
    assert_eq!(identity.conversation_id, witness.attachment.conversation_id);
    assert!(harness
        .registry
        .owned_target_is_recording(&target, &authority.token));
    assert_ne!(identity.nonce, displaced.identity().nonce);
    assert_eq!(
        harness.registry.publish_and_activate(&displaced),
        Err(LiveAgentRegistryError::NotAttached)
    );
    for holder in ["original-command-worker", "replacement-command-worker"] {
        let worker =
            super::sdk_conformance_tests::command_worker_for_startup(harness, holder).await;
        authority
            .run(worker.run_scheduled(&id))
            .await
            .unwrap()
            .unwrap();
    }
    let prompts = harness.backend.prompt_acceptances();
    let [accepted] = prompts.as_slice() else {
        panic!("expected one native prompt");
    };
    assert_eq!(accepted.slot, slot);
    assert_eq!(
        accepted.conversation_id,
        layer3_adapter::ConversationId::new(conversation.as_str())
    );
    assert!(matches!(accepted.content.as_slice(),
        [layer3_adapter::ContentBlock::Text(text)] if text.text == "Run exactly once"));
    let command = harness.store.get_command(&id).await.unwrap().unwrap();
    let dispatch = command.work.dispatch.as_ref().expect("a durable dispatch");
    let running = harness.stored(&agent.id).await;
    let operation = running.conversation.operation.as_ref().unwrap();
    assert_eq!(command.receipt.envelope.command_id, id);
    assert_eq!(dispatch.claim.command_id, id);
    assert_eq!(dispatch.claim.agent_id, agent.id);
    assert_eq!(dispatch.claim.holder, "original-command-worker");
    assert_eq!(dispatch.claim.fence, 1);
    assert_eq!(dispatch.operation_sequence, operation.sequence);
    assert_eq!(
        Some(dispatch.turn_sequence),
        running.conversation.active_turn
    );
    assert_eq!(dispatch.runtime_generation, identity.runtime_generation);
    assert_eq!(
        accepted.prompt_id,
        layer3_adapter::PromptIdentity::new(
            &conversation,
            dispatch.runtime_generation,
            dispatch.turn_sequence
        )
    );
    assert_eq!(
        command.work.observation.as_ref().unwrap().delivery,
        AgentOperationDelivery::WriteConfirmed
    );
    assert_eq!(
        harness
            .store
            .agent_log(&agent.id, 0, 100)
            .await
            .unwrap()
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::OwnerMessage { .. }))
            .count(),
        1
    );
    assert!(fixture
        .try_run_startup_if_due(&agent.id)
        .await
        .unwrap()
        .is_none());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at disposable replica set"]
async fn c3e_recovery_reuses_admitted_key_after_lost_commit() {
    super::first_message_publication_tests::ready_commit_reply_loss(true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn c3e_parked_observation_cannot_publish_over_successor() {
    super::connection_recovery_cases::c3e_parked_observation_cannot_publish_over_successor().await;
}

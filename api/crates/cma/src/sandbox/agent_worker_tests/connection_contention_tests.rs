//! Exercise normal worker reconnection after a definitively aborted publication.
use super::*;
use crate::sandbox::agent_scheduler::AgentScheduler;
use crate::store::MongoSandboxStore;
use mongodb::bson::doc;
use tokio::sync::{watch, Notify};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn idle_due_work_discovery_wake_reaches_mongo_before_fallback() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    for paced in [false, true] {
        let database = format!("cma_due_wake_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let harness =
            Harness::with_store(store.clone(), Arc::new(EmptyAgentSkillResolver), 1).await;
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let metrics = recorder.handle();
        let _recording = metrics::set_default_local_recorder(&recorder);
        let discoveries = metrics::counter!(
            "cma_worker_operations_total",
            "worker" => "agents",
            "phase" => "discovery",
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
                            line.starts_with("cma_worker_operations_total{")
                                && line.contains("worker=\"agents\"")
                                && line.contains("phase=\"discovery\"")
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
        let scheduler = AgentScheduler::new(harness.worker.clone(), store.agent_admitted.clone())
            .with_idle_discovery_pacing(paced)
            .spawn(signal);
        wait_for_scan(1).await;
        let agent = harness.admit("due-work-wake", vec![]).await;
        let committed = tokio::time::Instant::now();
        wait_for_scan(2).await;
        println!(
            "DUE_DISCOVERY paced={paced} wake_ms={:.3}",
            committed.elapsed().as_secs_f64() * 1e3
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let stored = harness.stored(&agent.id).await;
                if stored.work.lease.is_some() || stored.revision != agent.revision {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("Agent scheduler advanced the admitted work");
        shutdown.send(true).unwrap();
        scheduler.await.unwrap();
        client.database(&database).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn idle_reconciliation_pacing_recovers_the_same_connection_with_and_without_a_wake() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    for (paced, wake, limit) in [(false, false, 3), (true, false, 7), (true, true, 3)] {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let metrics = recorder.handle();
        let _recording = metrics::set_default_local_recorder(&recorder);
        let database = format!("cma_idle_reconcile_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let harness = Harness::with_store(store, Arc::new(EmptyAgentSkillResolver), 1).await;
        let admitted = harness.admit("connection-recovery", vec![]).await;
        let agent = harness.drive_ready(&admitted.id).await;
        let target = Harness::target(&agent);
        let history = harness.store.agent_log(&agent.id, 0, 100).await.unwrap();
        let parent_ready = Arc::new(Notify::new());
        let (shutdown, signal) = watch::channel(false);
        let scheduler = AgentScheduler::new(harness.worker.clone(), Arc::new(Notify::new()))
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
        harness.registry.fence(
            &agent.id,
            agent.conversation.runtime_generation,
            agent.work.next_fence - 1,
        );
        assert!(harness.registry.resolve(&target).is_none());
        if wake {
            parent_ready.notify_waiters();
        }
        tokio::time::timeout(Duration::from_secs(limit), async {
            while harness.registry.resolve(&target).is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("original conversation reattached");
        let elapsed_ms = started.elapsed().as_millis();
        shutdown.send(true).unwrap();
        scheduler.await.unwrap();
        let recovered = harness.stored(&agent.id).await;
        assert_eq!(recovered.status, AgentStatus::Ready);
        assert_eq!(recovered.work.step, AgentWorkStep::None);
        assert_eq!(Harness::target(&recovered), target);
        assert!(harness
            .store
            .agent_log(&agent.id, 0, 100)
            .await
            .unwrap()
            .starts_with(&history));
        println!("IDLE_RECONCILIATION paced={paced} parent_wake={wake} reconnect_ms={elapsed_ms}");
        client.database(&database).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at disposable replica set"]
async fn connection_contention_recovers_through_normal_worker_and_sends_input_once() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let app = format!("cma-connection-contention-{suffix}");
    let database = format!("cma_connection_contention_{suffix}");
    let admin = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let client = mongodb::Client::with_options(options).unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let mut harness =
        Harness::with_store(store.clone(), Arc::new(EmptyAgentSkillResolver), 1).await;
    harness.now = SystemTime::now();
    let agent = harness
        .admit_with_first_message("connection-conflict", vec![], Some("Run exactly once"))
        .await;
    for _ in 0..4 {
        // Each step publishes ready_at using its execution time, which can pass
        // harness.now on a slow claim. Match the scheduler's fresh claim clock
        // (api/crates/cma/src/sandbox/agent_scheduler.rs:296).
        // 250 polls allow 5 s of 20 ms sleeps per step before asserting failure.
        for attempt in 0..250 {
            if harness
                .worker
                .run_one(&agent.id, SystemTime::now())
                .await
                .unwrap()
            {
                break;
            }
            assert!(attempt < 249, "startup work did not become claimable");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    let pending = harness.stored(&agent.id).await;
    assert_eq!(pending.work.step, AgentWorkStep::PublishConnection);
    let now = SystemTime::now();
    let claimed = store
        .claim_agent_work(
            &agent.id,
            "agent-worker",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(18 * 60)),
        )
        .await
        .unwrap()
        .unwrap();
    let target = Harness::target(&claimed);
    let attachment = harness
        .registry
        .staged_attachment(&target, claimed.work.lease.as_ref().unwrap().fence)
        .unwrap()
        .unwrap();
    harness.registry.publish_and_activate(&attachment).unwrap();
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 40_i32},
            "data": {"failCommands": ["update"], "appName": app,
                "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"]},
        })
        .await
        .unwrap();
    let outcome = harness
        .worker
        .finish_connection_publication(claimed.clone(), &attachment, None, now)
        .await;
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    outcome.unwrap();
    let retrying = harness.stored(&agent.id).await;
    assert_eq!(retrying.work.step, AgentWorkStep::PublishConnection);
    assert!(retrying.work.lease.is_none());
    assert_eq!(
        retrying.conversation.first_message,
        claimed.conversation.first_message
    );
    let retry_at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&retrying.work.ready_at).unwrap());
    // This enters publish_connection, performs runtime adoption/reconnect,
    // transfers the live channel to fresh authority and commits the next step.
    assert!(harness.worker.run_one(&agent.id, retry_at).await.unwrap());
    let connected = harness.stored(&agent.id).await;
    assert_eq!(connected.work.step, AgentWorkStep::DispatchFirstMessage);
    assert_eq!(
        connected.conversation.first_message,
        claimed.conversation.first_message
    );
    let rebound = harness
        .registry
        .attachment(&target, connected.work.next_fence - 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        rebound.identity().authority_fence,
        connected.work.next_fence - 1
    );
    assert!(rebound.identity().authority_fence > attachment.identity().authority_fence);
    // Connection publication advances ready_at beyond retry_at by its elapsed
    // execution time. Keep the simulated retry clock, but let it advance while
    // polling, with the same 250-poll / 20 ms bound as startup.
    let dispatch_started = tokio::time::Instant::now();
    for attempt in 0..250 {
        if harness
            .worker
            .run_one(&agent.id, retry_at + dispatch_started.elapsed())
            .await
            .unwrap()
        {
            break;
        }
        assert!(attempt < 249, "first message work did not become claimable");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let done = harness.stored(&agent.id).await;
    assert_eq!(done.work.step, AgentWorkStep::None);
    assert_eq!(
        done.conversation.conversation_id,
        claimed.conversation.conversation_id
    );
    assert_eq!(
        done.conversation.runtime_generation,
        claimed.conversation.runtime_generation
    );
    assert_eq!(
        done.conversation.first_message.as_ref().unwrap().state,
        FirstMessageDelivery::WriteConfirmed
    );
    assert_eq!(done.conversation.first_message.as_ref().unwrap().attempt, 1);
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
    assert!(!harness
        .worker
        .run_one(&agent.id, retry_at + Duration::from_secs(1))
        .await
        .unwrap());
    client.database(&database).drop().await.unwrap();
}

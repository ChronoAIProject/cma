use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use layer2_core::{rfc3339_at, warm_pool::WarmPoolLane};
use layer3_adapter::agent_sandbox::{unrestricted_isolation_profile_sha256, AgentSandboxClient};
use mongodb::{
    bson::{doc, Document},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client,
};
use tokio::sync::{mpsc, watch};

use super::fixture::{
    k8s_config, native_plan, run_in_fixture_thread, ColdAmEnv, CLUSTER_API_AUTHORITY,
};
use crate::{
    sandbox::native_prepared::{
        PreparedPlans,
        worker_v2::{tests::test_routing, NativePreparedWorkerV2, PreparedBufferTargets},
        PreparedReservationRunner,
    },
    store::{
        native_prepared::tests::admit_existing_prepared,
        warm_pools_v2::{
            layer3_bridge::Layer3WarmPoolBridge, migrate_test_db,
            prepared_buffer::MongoPreparedBufferPort, MongoWarmPoolV2Store,
            PromoteLaneCandidateInput, StageLaneCandidateInput, WarmPoolV2Store,
        },
        MongoSandboxStore,
    },
};

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the layer4-runtime test binary"]
fn production_admission_cannot_restore_ready_after_v2_cutover() {
    run_in_fixture_thread("wpv2-cutover-during-ready-health", cutover_during_health);
}

async fn cutover_during_health() {
    let env = ColdAmEnv::start().await;
    migrate_test_db(&env.client_a.database(&env.db_name)).await;
    let (prepared, _, ready) = Box::pin(env.prepare_to_ready()).await;
    let id = prepared.id.as_str();
    let revision = ready.get_i64("revision").unwrap();
    let previous_fence = ready
        .get_document("lease_token")
        .unwrap()
        .get_i64("fence")
        .unwrap();
    let now = SystemTime::now();
    let created = rfc3339_at(now - Duration::from_secs(120));
    let expired = rfc3339_at(now - Duration::from_secs(60));
    let aged = env
        .collection
        .update_one(
            doc! {"_id": id, "state": "ready", "revision": revision},
            doc! {"$set": {
                "record.payload.created_at": &created,
                "record.payload.updated_at": &expired,
                "check_after": &expired,
            }},
        )
        .await
        .unwrap();
    assert_eq!(aged.modified_count, 1);
    assert!(env
        .am_a
        .store
        .consumed_native_prepared_for_sandbox(&prepared.id)
        .await
        .expect("ordinary reader accepts the aged Ready reservation")
        .is_none());

    let (client, mut completions) = monitor_ready_completion(id).await;
    let store = MongoSandboxStore::open(&client, &env.db_name)
        .await
        .unwrap()
        .with_released_runtime(Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
            env.deployment.image.uri.clone(),
            None,
        )));
    assert!(
        store.install_prepared_ready_health(PreparedReservationRunner::new(
            env.am_a.adapter.clone(),
            "test",
        ))
    );

    let pools = Arc::new(MongoWarmPoolV2Store::for_sandbox_store(&store, "test"));
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let lane = WarmPoolLane::Agent;
    let seeded = pools
        .bootstrap_seed_lane_releases(Some(&env.deployment.image.uri), None, now)
        .await
        .unwrap();
    assert_eq!(
        seeded[0].release.active_image.as_deref(),
        Some(env.deployment.image.uri.as_str())
    );
    let plan = native_plan(&env.deployment.image.uri);
    let (validated, release_health) = env.am_a.adapter.arm_hold_before_commit();
    let admission = admit_existing_prepared(&store, &plan);
    tokio::pin!(admission);
    tokio::select! {
        result = validated => result.unwrap(),
        _ = &mut admission => panic!("admission finished before validating the stale Ready proof"),
        _ = tokio::time::sleep(Duration::from_secs(10)) => panic!("Ready health did not reach the commit barrier"),
    }
    let claimed = env.majority_doc(id).await;
    assert_eq!(claimed.get_str("state").unwrap(), "ready");
    assert_eq!(claimed.get_i64("revision").unwrap(), revision);
    let token = claimed.get_document("lease_token").unwrap();
    assert_eq!(token.get_i64("fence").unwrap(), previous_fence + 1);

    let next_image = "example.invalid/cma-runtime:successor";
    let next_pool = "ready-health-cutover-successor";
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let candidate = pools
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane,
            expected_release_seq: Some(seeded[0].release.release_seq),
            pool_id: next_pool.into(),
            target_image: next_image.into(),
            isolation_profile_sha256: unrestricted_isolation_profile_sha256(),
            target_replicas: 1,
            configuration: None,
            op_id: "stage:ready-health-cutover".into(),
            owner_member: "member-a".into(),
            now_ms: now,
        })
        .await
        .unwrap();
    let promoted = pools
        .tx_promote_lane_candidate(&PromoteLaneCandidateInput {
            lane,
            expected_lane_fence: Some(candidate.lane.release.op_lease.unwrap().op_fence),
            candidate_pool_id: next_pool.into(),
            candidate_release_seq: candidate.candidate_target.target.release_seq,
            owner_member: "member-a".into(),
            cooldown_ms: 120_000,
            now_ms: now,
        })
        .await
        .unwrap();
    assert_eq!(
        promoted.lane.release.active_image.as_deref(),
        Some(next_image)
    );

    let pool_client =
        AgentSandboxClient::new(env.api.kube_client(), k8s_config(), CLUSTER_API_AUTHORITY)
            .unwrap();
    let provider =
        Layer3WarmPoolBridge::new(Arc::new(pool_client.warm_pools().clone())).into_port();
    let follower = Arc::new(
        env.am_b
            .store
            .as_ref()
            .clone()
            .with_released_runtime(Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
                next_image.to_owned(),
                None,
            ))),
    );
    let buffer = Arc::new(MongoPreparedBufferPort::for_sandbox_store(
        follower,
        pools.clone(),
        PreparedPlans {
            agent: Some(native_plan(next_image)),
            machine: None,
        },
        env.am_b.adapter.clone(),
        "test",
    ));
    let (_router, routing, wake) = test_routing("member-a");
    let worker = NativePreparedWorkerV2::new(
        pools,
        provider,
        buffer,
        routing,
        wake,
        PreparedBufferTargets {
            agent: 0,
            machine: 0,
        },
    );
    let (shutdown, stop) = watch::channel(false);
    let task = worker.spawn(stop);
    let retired = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let row = env.majority_doc(id).await;
            if row.get_str("state").unwrap() == "retiring" {
                break row;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("V2 cutover must mark the held reservation retiring");
    shutdown.send(true).unwrap();
    task.await.unwrap();
    assert_eq!(
        retired.get_str("retire_reason").unwrap(),
        "lane_release_cutover"
    );
    assert_eq!(retired.get_document("lease_token").unwrap(), token);

    release_health.send(()).unwrap();
    let (predicate, matched) = tokio::time::timeout(Duration::from_secs(10), completions.recv())
        .await
        .expect("the successful health probe must attempt durable completion")
        .unwrap();
    assert_eq!(matched, 0, "late Ready completion overwrote cutover");
    assert_eq!(predicate.get_str("state").unwrap(), "ready");
    assert_eq!(predicate.get_document("lease_token").unwrap(), token);
    assert_eq!(predicate.get_i64("revision").unwrap(), revision);
    assert_eq!(env.majority_doc(id).await, retired);

    let admitted = tokio::time::timeout(Duration::from_secs(10), &mut admission)
        .await
        .unwrap();
    assert_ne!(admitted.id, prepared.id);
    assert!(admitted.runtime.is_none());
    assert_eq!(env.majority_doc(id).await, retired);
    env.cleanup().await;
}

async fn monitor_ready_completion(id: &str) -> (Client, mpsc::UnboundedReceiver<(Document, i64)>) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let id = id.to_owned();
    let pending = Mutex::new(None);
    let (sender, receiver) = mpsc::unbounded_channel();
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event)
            if event.command.get_str("update").ok() == Some("native_prepared_sandboxes") =>
        {
            let Some(update) = event
                .command
                .get_array("updates")
                .ok()
                .and_then(|updates| updates.first())
                .and_then(|entry| entry.as_document())
            else {
                return;
            };
            let (Ok(query), Ok(replacement)) = (update.get_document("q"), update.get_document("u"))
            else {
                return;
            };
            if query.get_str("_id").ok() == Some(id.as_str())
                && replacement.get_str("state").ok() == Some("ready")
            {
                *pending.lock().unwrap() = Some((event.request_id, query.clone()));
            }
        }
        CommandEvent::Succeeded(event) if event.command_name == "update" => {
            let mut pending = pending.lock().unwrap();
            if pending
                .as_ref()
                .is_some_and(|(request, _)| *request == event.request_id)
            {
                let (_, query) = pending.take().unwrap();
                let matched = event
                    .reply
                    .get_i64("n")
                    .or_else(|_| event.reply.get_i32("n").map(i64::from))
                    .unwrap();
                let _ = sender.send((query, matched));
            }
        }
        _ => {}
    }));
    (Client::with_options(options).unwrap(), receiver)
}

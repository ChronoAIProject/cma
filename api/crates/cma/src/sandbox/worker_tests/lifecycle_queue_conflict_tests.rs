use super::*;

use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{AgentLogStore, AgentStore};
use layer2_core::sandbox::Agent;
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder};
use layer3_adapter::{AvailableCommandsUpdate, ConversationUpdate, SessionUpdate};

use super::lifecycle_queue_tests::{admit_revive_fixture, ready_agent};

async fn claimed_queue(harness: &Harness) -> (Sandbox, Agent, SystemTime) {
    let created = harness.create().await;
    let now = start_time(&created);
    harness.drive_active(&created.id, now).await;
    let agent = ready_agent(&created, now);
    harness.store.create_agent(agent.clone()).await.unwrap();
    let at = now + Duration::from_secs(1);
    admit_revive_fixture(harness, &created.id, at).await;
    let claimed = harness
        .store
        .claim_sandbox_work(
            &created.id,
            "worker-a",
            rfc3339_at(at),
            rfc3339_at(at + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    (claimed, agent, at)
}

#[tokio::test]
async fn restored_metadata_conflict_releases_only_queue_completion_for_prompt_retry() {
    let harness = Harness::new_with_retry_delay(
        Vec::new(),
        0,
        Duration::from_secs(60),
        Duration::from_secs(60),
    )
    .await;
    let (claimed, stale_agent, now) = claimed_queue(&harness).await;
    DurableAgentUpdateRecorder::new(harness.store.clone())
        .record_update(
            &stale_agent.id,
            stale_agent.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Said(SessionUpdate::AvailableCommandsUpdate(
                AvailableCommandsUpdate::new(Vec::new()),
            )),
            rfc3339_at(now),
        )
        .await
        .unwrap();
    let published = harness
        .store
        .get_agent(&stale_agent.id)
        .await
        .unwrap()
        .unwrap();
    assert!(published.revision > stale_agent.revision);
    assert!(published.conversation.last_seq > stale_agent.conversation.last_seq);
    let logs = harness
        .store
        .agent_log(&stale_agent.id, 0, 50)
        .await
        .unwrap();
    let requests = harness.backend.requests().await;
    let authority = claimed.operation_lease().unwrap().clone();

    harness
        .worker
        .complete_lifecycle_queue_for_test(claimed.clone(), vec![stale_agent.clone()], now)
        .await
        .unwrap();

    let retry = harness.stored(&claimed.id).await;
    let retained = retry.in_flight_operation().unwrap();
    assert_eq!(retained.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(retained.phase, OpExecPhase::Executing);
    assert_eq!(retained.op_id, authority.op_id);
    assert_eq!(retained.originating_fence(), authority.originating_fence());
    assert_eq!(retained.deadline_at_ms, authority.deadline_at_ms);
    assert_eq!(retry.runtime, claimed.runtime);
    assert_eq!(retry.work.next_fence, claimed.work.next_fence);
    assert_eq!(retry.work.attempts, claimed.work.attempts + 1);
    assert!(retry.work.lease.is_none());
    assert_eq!(
        retry.work.ready_at,
        rfc3339_at(now + Duration::from_secs(5))
    );
    assert_eq!(
        harness.store.get_agent(&stale_agent.id).await.unwrap(),
        Some(published)
    );
    assert_eq!(
        harness
            .store
            .agent_log(&stale_agent.id, 0, 50)
            .await
            .unwrap(),
        logs
    );
    assert_eq!(harness.backend.requests().await.len(), requests.len());
    assert!(!harness.worker.run_one(&claimed.id, now).await.unwrap());

    let retry_at = now + Duration::from_secs(5);
    harness.run(&claimed.id, retry_at).await;
    let published_parent = harness.stored(&claimed.id).await;
    assert_eq!(published_parent.status, SandboxStatus::Active);
    assert!(published_parent.in_flight_operation().is_none());
    assert_eq!(
        published_parent.operation_lease().unwrap().op_id,
        authority.op_id
    );
    assert_eq!(
        harness.stored(&claimed.id).await.status,
        SandboxStatus::Active
    );
    let final_agent = harness
        .store
        .get_agent(&stale_agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        final_agent.conversation.conversation_id,
        stale_agent.conversation.conversation_id
    );
    assert_eq!(
        harness
            .store
            .agent_log(&stale_agent.id, 0, 50)
            .await
            .unwrap(),
        logs
    );
}

pub(super) async fn verify_revive_preserves_concurrently_admitted_command() {
    use super::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
    use layer3_adapter::wire::v4::RuntimeIdentity;
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = format!("b3_concurrent_command_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let commands = client
        .database(&database)
        .collection::<Document>("agent_commands");
    let at = layer2_core::now_rfc3339();
    let (reviving, lease, agent, original, tombstones) = store.admit_reopen_fixture(&at).await;
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let ctx = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    let handle = RuntimeHandle::new(
        reviving
            .retained_runtime_binding()
            .unwrap()
            .runtime_id
            .clone(),
    );
    let runtime = RuntimeIdentity {
        sandbox_id: reviving.id.to_string(),
        generation: ctx.runtime_generation,
        home_identity: reviving
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
        boot_id: "b".repeat(32),
    };
    let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        runtime.clone(),
        false,
    ));
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let status = adapter.status().unwrap();
    let phases = store.sandbox_phases("reviving");
    let now_ms = phases.server_time_ms().await.unwrap();
    let batch =
        SandboxWorker::retained_reopen_fixture_batch(&lease, runtime, &agent, tombstones, now_ms);
    let (receipt, late) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(
            worker.dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &status, batch),
            adapter.before_releasing_reply(async {
                let late = store
                    .reserve_retained_reopen_fixture_command(&reviving, &agent)
                    .await;
                assert_ne!(
                    late.receipt.envelope.command_id,
                    original.receipt.envelope.command_id
                );
                let row = commands
                    .find_one(doc! {"_id": late.receipt.envelope.command_id.as_str()})
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(row.get_str("status").unwrap(), "admitted");
                let binding = row.get_document("revive_operation").unwrap();
                assert_eq!(binding.get_str("op_id").unwrap(), ctx.lease.op_id);
                assert_eq!(
                    store.get_agent(&agent.id).await.unwrap(),
                    Some(agent.clone())
                );
                late
            })
        )
    })
    .await
    .expect("the receiver must hold the batch reply until the second command commits");
    let publish_ms = phases.server_time_ms().await.unwrap();
    assert_eq!(
        receipt
            .unwrap()
            .publish(&store, &ctx, publish_ms, &at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        store
            .get_sandbox(&reviving.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Active
    );
    for admitted in [original, late] {
        let command = store
            .get_command(&admitted.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(command.receipt, admitted.receipt);
        assert_eq!(command.queue_deadline, admitted.queue_deadline);
        assert_eq!(command.work, admitted.work);
        assert_eq!(command.revision, admitted.revision + 1);
        assert_eq!(command.status, AgentResponseStatus::Queued);
    }
    assert_eq!(adapter.executions(), 1);
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
async fn queue_completion_conflict_never_reschedules_a_changed_parent() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (claimed, agent, now) = claimed_queue(&harness).await;
    let mut changed = claimed.clone();
    changed.revision += 1;
    changed.updated_at = rfc3339_at(now + Duration::from_secs(1));
    harness
        .store
        .save_sandbox(claimed.revision, changed.clone())
        .await
        .unwrap();
    assert_eq!(
        harness
            .worker
            .complete_lifecycle_queue_for_test(claimed, vec![agent.clone()], now)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(harness.stored(&changed.id).await, changed);
    assert_eq!(
        harness.store.get_agent(&agent.id).await.unwrap(),
        Some(agent)
    );
}

#[tokio::test]
async fn queue_completion_conflict_never_releases_a_replacement_workers_lease() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (claimed, agent, now) = claimed_queue(&harness).await;
    let takeover_at = now + Duration::from_secs(61);
    let replacement = harness
        .store
        .claim_sandbox_work(
            &claimed.id,
            "worker-b",
            rfc3339_at(takeover_at),
            rfc3339_at(takeover_at + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(
        replacement.work.lease.as_ref().unwrap().fence > claimed.work.lease.as_ref().unwrap().fence
    );
    assert_eq!(
        harness
            .worker
            .complete_lifecycle_queue_for_test(claimed, vec![agent.clone()], now)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(harness.stored(&replacement.id).await, replacement);
    assert_eq!(
        harness.store.get_agent(&agent.id).await.unwrap(),
        Some(agent)
    );
}

pub(super) async fn verify_c1b_paused_update_replay() {
    use super::lifecycle_queue_tests::b3_mongo_contracts::complete_c1b_retained_revive;
    use crate::store::MongoOperationStore;
    use crate::store::MongoSandboxStore;
    use axum::{
        body::{to_bytes, Body},
        http::{Method, Request, StatusCode},
    };
    use layer1_public::rest::{hierarchy_router, HierarchyState};
    use layer2_core::sandbox::{
        FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxRuntimeUpdateService,
        WorkspaceService,
    };
    use serde_json::{json, Value};
    use tower::ServiceExt as _;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("b3_c1b_pinned_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let paused = store.seed_retained_paused_sandbox("sbx_c1b_update").await;
    let original = paused.retained_runtime_binding().unwrap();
    let target = format!("ghcr.io/fixture/runtime@sha256:{}", "b".repeat(64));
    let newer = format!("ghcr.io/fixture/runtime@sha256:{}", "c".repeat(64));
    let router = |store: Arc<MongoSandboxStore>, operations: MongoOperationStore, latest| {
        let profiles = Arc::new(InMemoryProfileStore::default());
        hierarchy_router(
            HierarchyState::new(
                SandboxService::new(
                    store.clone(),
                    profiles.clone(),
                    SandboxPolicy::default(),
                    Arc::new(FixedSandboxCredentialPrerequisite::Ready),
                ),
                WorkspaceService::new(store.clone(), profiles),
                HierarchyReadService::new(store.clone()),
                Arc::new(operations),
            )
            .with_runtime_updates(Arc::new(SandboxRuntimeUpdateService::new(store, latest))),
        )
    };
    let call = |method: Method, subject: SubjectId| {
        let path = format!("/api/v1/sandboxes/{}", paused.id);
        let mut request = if method == Method::POST {
            Request::post(format!("{path}/runtime-update"))
                .header("Idempotency-Key", "c1b-pinned-intent")
                .header("Content-Type", "application/json")
                .body(Body::from(json!({"target_version": &target}).to_string()))
        } else {
            Request::get(path).body(Body::empty())
        }
        .unwrap();
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(subject));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        request
    };

    let operations = MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let first = router(store.clone(), operations, target.clone())
        .oneshot(call(Method::POST, paused.owner.clone()))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    let first = to_bytes(first.into_body(), 64 * 1024).await.unwrap();
    let view: Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(view["status"], "reviving");
    assert_eq!(view["runtime_update"]["state"], "queued");
    assert_eq!(
        view["runtime_update"]["current_version"],
        original.runtime_version
    );
    assert_eq!(view["runtime_update"]["target_version"], target);

    let admitted = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    let shard = layer2_core::sandbox_shard_id(paused.id.as_str());
    let operation = store
        .read_admitted_sandbox_operation(&paused.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        operation.lease.op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::ReviveSandbox
    );
    assert_eq!(admitted.status, SandboxStatus::Reviving);
    assert_eq!(admitted.pending_followup_update(), Some(target.as_str()));
    assert!(admitted.runtime_update_request().is_none());
    assert_eq!(admitted.retained_runtime_binding(), Some(original));
    assert_eq!(admitted.lifecycle.home, paused.lifecycle.home);
    assert_eq!(admitted.profile, paused.profile);

    let restarted_client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let restarted_store = Arc::new(
        MongoSandboxStore::open(&restarted_client, &name)
            .await
            .unwrap(),
    );
    let operations = MongoOperationStore::open_for_test(&restarted_client, &name)
        .await
        .unwrap();
    let restarted = router(restarted_store.clone(), operations, newer.clone());
    let repeated = restarted
        .clone()
        .oneshot(call(Method::POST, paused.owner.clone()))
        .await
        .unwrap();
    assert_eq!(repeated.status(), StatusCode::ACCEPTED);
    assert_eq!(
        to_bytes(repeated.into_body(), 64 * 1024).await.unwrap(),
        first
    );
    let replay = restarted_store
        .read_admitted_sandbox_operation(&paused.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replay.lease, operation.lease);
    assert_eq!(
        restarted_store.get_sandbox(&paused.id).await.unwrap(),
        Some(admitted.clone())
    );

    let observed = restarted
        .clone()
        .oneshot(call(Method::GET, paused.owner.clone()))
        .await
        .unwrap();
    assert_eq!(observed.status(), StatusCode::OK);
    let observed: Value =
        serde_json::from_slice(&to_bytes(observed.into_body(), 64 * 1024).await.unwrap()).unwrap();
    assert_eq!(
        observed["runtime_update"]["current_version"],
        original.runtime_version
    );
    assert_eq!(observed["runtime_update"]["target_version"], target);
    assert_eq!(observed["runtime_update"]["latest_version"], newer);
    let denied = restarted
        .oneshot(call(Method::GET, SubjectId::new("other-owner")))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    let active = complete_c1b_retained_revive(restarted_store, &replay, &admitted).await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(
        active.runtime.as_ref().unwrap().runtime_version,
        original.runtime_version
    );
    assert_eq!(active.lifecycle.home, paused.lifecycle.home);
    assert_eq!(active.pending_followup_update(), Some(target.as_str()));
    client.database(&name).drop().await.unwrap();
}

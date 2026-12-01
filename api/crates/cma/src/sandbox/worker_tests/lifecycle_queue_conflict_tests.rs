use super::*;

use layer2_core::sandbox::store::{AgentLogStore, AgentStore};

pub(super) async fn verify_restored_metadata_conflict_rejects_stale_revive_publication() {
    use super::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, TimeoutPersistence};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::{AgentLogKind, SandboxStoreError};
    use layer3_adapter::wire::v4::RuntimeIdentity;
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = format!("b3_queue_metadata_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let at = layer2_core::now_rfc3339();
    let (reviving, lease, original, _, tombstones) = store.admit_reopen_fixture(&at).await;
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let ctx = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease, lease);
    let source = reviving.retained_runtime_binding().unwrap();
    let handle = RuntimeHandle::new(&source.runtime_id);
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
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &lease, runtime, &original, tombstones, now_ms,
    );
    let (receipt, ()) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(
            worker.dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &status, batch),
            adapter.before_releasing_reply(async {
                let mut updated = original.clone();
                updated.revision += 1;
                updated.updated_at = at.clone();
                store.save_agent(original.revision, updated).await.unwrap();
                store
                    .append_agent_log(
                        &original.id,
                        at.clone(),
                        AgentLogKind::AvailableCommandsSet {
                            commands: Vec::new(),
                        },
                    )
                    .await
                    .unwrap();
            }),
        )
    })
    .await
    .expect("metadata must commit before delivery of the Op 7 receipt");
    let published = store.get_agent(&original.id).await.unwrap().unwrap();
    assert!(published.revision > original.revision);
    assert!(published.conversation.last_seq > original.conversation.last_seq);
    let logs = store.agent_log(&original.id, 0, 50).await.unwrap();

    let rows = client
        .database(&database)
        .collection::<Document>("sandboxes");
    let filter = doc! {"_id": reviving.id.as_str()};
    let before = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let publish_ms = phases.server_time_ms().await.unwrap();
    let result = receipt
        .unwrap()
        .publish(&store, &ctx, publish_ms, &at)
        .await;
    assert!(
        matches!(result, Err(SandboxStoreError::Corrupt(ref detail)) if detail.contains("output position changed")),
        "the old receipt must refuse the changed output position: {result:?}"
    );
    assert_eq!(rows.find_one(filter.clone()).await.unwrap(), Some(before));

    let retry_at = publish_ms + 5_000;
    assert_eq!(
        phases.schedule_retry(&ctx, retry_at).await.unwrap(),
        Confirmed::Applied(())
    );
    assert!(
        store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .is_none(),
        "the scheduler must respect the persisted retry time"
    );
    let parent = rows.find_one(filter).await.unwrap().unwrap();
    assert_eq!(parent.get_i64("op_retry_at_ms").unwrap(), retry_at);
    assert_eq!(
        parent.get_i64("op_attempt").unwrap(),
        i64::from(ctx.attempt + 1)
    );
    let retained = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(retained.status, SandboxStatus::Reviving);
    assert_eq!(retained.operation_lease(), Some(&lease));
    assert_eq!(retained.retained_runtime_binding(), Some(source));
    assert_eq!(retained.runtime, reviving.runtime);
    assert_eq!(
        published.conversation.conversation_id,
        original.conversation.conversation_id
    );
    assert_eq!(
        store.get_agent(&original.id).await.unwrap(),
        Some(published)
    );
    assert_eq!(store.agent_log(&original.id, 0, 50).await.unwrap(), logs);
    assert_eq!(adapter.executions(), 1);
    client.database(&database).drop().await.unwrap();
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

pub(super) async fn verify_revived_command_dispatch_once(abandon_dispatch: bool) {
    use super::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::agent_io::{
        AgentCommandStore, AgentCommandWorker, AgentResponseStatus,
    };
    use layer2_core::sandbox::{
        AgentMessageAssembly, AgentOperationDelivery, AgentStatus, AgentUpdateRecorder,
    };
    use layer3_adapter::wire::v4::RuntimeIdentity;
    use layer3_adapter::{
        ConversationInput, ConversationInputSender, ConversationUpdate, PromptResponse,
        TurnStopReason,
    };

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = format!("b3_queued_command_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open_revival_command_fixture(&client, &database).await;
    let at = layer2_core::now_rfc3339();
    let (reviving, lease, agent, queued, tombstones) = store.admit_reopen_fixture(&at).await;
    let command_id = queued.receipt.envelope.command_id.clone();
    let inputs = Arc::new(Mutex::new(Vec::new()));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let input = ConversationInputSender::spawn(4, {
        let inputs = inputs.clone();
        let entered = entered.clone();
        let release = release.clone();
        move |input| {
            inputs.lock().unwrap().push(input);
            let entered = entered.clone();
            let release = release.clone();
            async move {
                if abandon_dispatch {
                    entered.notify_one();
                    release.notified().await;
                }
                Ok(())
            }
        }
    });
    let execution = store
        .revival_command_execution_fixture(&reviving, &agent, input)
        .await;
    let worker =
        AgentCommandWorker::new(store.clone(), execution.clone(), "original".into()).unwrap();
    worker.run_scheduled(&command_id).await.unwrap();
    assert_eq!(store.get_command(&command_id).await.unwrap(), Some(queued));
    assert!(inputs.lock().unwrap().is_empty());

    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let ctx = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    let source = reviving.retained_runtime_binding().unwrap();
    let handle = RuntimeHandle::new(&source.runtime_id);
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
    let provider = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        runtime.clone(),
        false,
    ));
    let revive_worker = retained_worker(store.clone(), provider.clone()).await;
    let status = provider.status().unwrap();
    let phases = store.sandbox_phases("reviving");
    let now_ms = phases.server_time_ms().await.unwrap();
    let batch =
        SandboxWorker::retained_reopen_fixture_batch(&lease, runtime, &agent, tombstones, now_ms);
    let (receipt, ()) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(
            revive_worker
                .dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &status, batch),
            provider.before_releasing_reply(async {}),
        )
    })
    .await
    .expect("the retained runtime must acknowledge the reopen");
    assert_eq!(
        receipt
            .unwrap()
            .publish(&store, &ctx, phases.server_time_ms().await.unwrap(), &at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let active = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    let released = store.get_command(&command_id).await.unwrap().unwrap();
    assert_eq!(released.status, AgentResponseStatus::Queued);
    assert!(released.work.dispatch.is_none());

    let ready = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        ready.conversation.runtime_generation,
        Some(ctx.runtime_generation)
    );

    let restarted = AgentCommandWorker::new(store.clone(), execution, "successor".into()).unwrap();
    if abandon_dispatch {
        let task = tokio::spawn({
            let command_id = command_id.clone();
            async move { worker.run_scheduled(&command_id).await }
        });
        tokio::time::timeout(Duration::from_secs(5), entered.notified())
            .await
            .expect("the original owner must fence and send the admitted command");
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        release.notify_one();
    } else {
        worker.run_scheduled(&command_id).await.unwrap();
    }
    let first = store.get_command(&command_id).await.unwrap().unwrap();
    assert!(first.work.dispatch.is_some());
    let working = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(working.status, AgentStatus::Working);
    assert_eq!(
        working.conversation.operation.as_ref().unwrap().state,
        if abandon_dispatch {
            AgentOperationDelivery::DispatchFenced
        } else {
            AgentOperationDelivery::WriteConfirmed
        }
    );
    restarted.run_scheduled(&command_id).await.unwrap();
    assert_eq!(
        store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .operation,
        working.conversation.operation
    );
    if abandon_dispatch {
        SandboxWorker::assert_uncertain_retained_command_stays_fenced(
            store.clone(),
            &client.database(&database),
            &command_id,
        )
        .await;
    }
    assert!(matches!(
        inputs.lock().unwrap().as_slice(),
        [ConversationInput::RecoverablePrompt { .. }]
    ));

    DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            &agent.id,
            ctx.runtime_generation,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    restarted.run_scheduled(&command_id).await.unwrap();
    assert_eq!(
        store
            .get_command(&command_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentResponseStatus::Completed
    );
    assert_eq!(inputs.lock().unwrap().len(), 1);
    assert_eq!(provider.executions(), 1);
    client.database(&database).drop().await.unwrap();
}

pub(super) async fn verify_stale_revive_cannot_publish_or_reschedule(takeover: bool) {
    use super::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer3_adapter::wire::v4::RuntimeIdentity;
    use mongodb::bson::{doc, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = format!("b3_queue_stale_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let at = layer2_core::now_rfc3339();
    let (reviving, _, agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let incumbent = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    let handle = RuntimeHandle::new(&reviving.retained_runtime_binding().unwrap().runtime_id);
    let runtime = RuntimeIdentity {
        sandbox_id: reviving.id.to_string(),
        generation: incumbent.runtime_generation,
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
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &incumbent.lease,
        runtime,
        &agent,
        tombstones,
        now_ms,
    );
    let (receipt, ()) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(
            worker.dispatch_retained_reopen(&store, &incumbent, &reviving, &handle, &status, batch),
            adapter.before_releasing_reply(async {}),
        )
    })
    .await
    .expect("the retained batch must acknowledge before the custody race");
    let receipt = receipt.unwrap();
    let rows = client
        .database(&database)
        .collection::<Document>("sandboxes");
    let filter = doc! {"_id": reviving.id.as_str()};
    let expected = if takeover {
        assert_eq!(
            rows.update_one(
                filter.clone(),
                doc! {"$set": {
                    "op_lease.lease_until_ms": phases.server_time_ms().await.unwrap() - 1,
                }}
            )
            .await
            .unwrap()
            .modified_count,
            1
        );
        let expired = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let Confirmed::Applied(replacement) = phases
            .claim_expired_operation(&expired, "fixture-replacement", incumbent.owner_epoch + 1)
            .await
            .unwrap()
        else {
            panic!("the surviving member must acquire the expired operation");
        };
        assert!(replacement.lease.op_fence > incumbent.lease.op_fence);
        assert_eq!(replacement.lease.op_id, incumbent.lease.op_id);
        assert_eq!(
            replacement.lease.deadline_at_ms,
            incumbent.lease.deadline_at_ms
        );
        assert_eq!(replacement.keys(), incumbent.keys());
        Confirmed::StaleFence
    } else {
        assert_eq!(
            phases
                .mark_fencing_rollback(&incumbent, Some(RollbackCause::EffectRefused))
                .await
                .unwrap(),
            Confirmed::Applied(RollbackCause::EffectRefused),
        );
        let current = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(current.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(current.lease.op_fence, incumbent.lease.op_fence);
        Confirmed::Superseded
    };
    let parent = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let logs = store.agent_log(&agent.id, 0, 50).await.unwrap();
    let now_ms = phases.server_time_ms().await.unwrap();
    assert_eq!(
        receipt
            .publish(&store, &incumbent, now_ms, &at)
            .await
            .unwrap(),
        expected
    );
    assert_eq!(
        phases.schedule_retry(&incumbent, now_ms + 1).await.unwrap(),
        expected
    );
    assert_eq!(rows.find_one(filter).await.unwrap(), Some(parent));
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert_eq!(store.agent_log(&agent.id, 0, 50).await.unwrap(), logs);
    assert_eq!(adapter.executions(), 1);
    client.database(&database).drop().await.unwrap();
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

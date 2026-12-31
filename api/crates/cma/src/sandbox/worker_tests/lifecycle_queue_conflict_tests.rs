use super::*;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_dispatch_fixture_scope;
use crate::store::IMAGE_UPDATE_READS;

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::lifecycle::native_pause_revive::RetainedReviveBatch;
use crate::sandbox::worker::lifecycle::reopen_owned::RetainedReopenBatch;
use crate::store::MongoSandboxStore;
use futures_util::future::LocalBoxFuture;
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, AgentCommandStore};
use layer2_core::sandbox::store::{AgentLogStore, AgentStore, SandboxTransactionStore};
use layer2_core::sandbox::{Agent, AgentMessageAssembly, AgentUpdateRecorder};
use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use layer3_adapter::{AvailableCommandsUpdate, ConversationUpdate, RuntimeStatus, SessionUpdate};

#[derive(Clone, Copy)]
enum PublicationConflict {
    Metadata,
    Parent,
    Owner,
}

/// Build the placed batch dispatch in this synchronous frame, so the
/// scenario's poll frame keeps only the heap pointer.
fn placed_dispatch<'a>(
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    worker: &'a SandboxWorker,
    sandbox: &'a Sandbox,
    handle: &'a RuntimeHandle,
    observed: &'a RuntimeStatus,
    batch: RetainedReopenBatch,
) -> LocalBoxFuture<'a, layer3_adapter::Result<RetainedReviveBatch>> {
    Box::pin(retained_dispatch_fixture_scope(
        store,
        ctx,
        worker.dispatch_retained_reopen(store, ctx, sandbox, handle, observed, batch),
    ))
}

/// Build the receipt publication in this synchronous frame, so the caller's
/// poll frame keeps only the heap pointer.
fn publication<'a>(
    receipt: RetainedReviveBatch,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    now_ms: i64,
    at: &'a str,
) -> LocalBoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(receipt.publish(store, ctx, now_ms, at))
}

/// Build the retained fixture worker outside the scenario's poll frame.
fn retained_fixture_worker(
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter>,
) -> LocalBoxFuture<'static, Arc<SandboxWorker>> {
    use super::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;

    Box::pin(retained_worker(store, adapter))
}

/// The admitted Revive records shared by the conflict race and its outcome.
struct ConflictFixture {
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    at: String,
    reviving: Sandbox,
    lease: ActiveOpLease,
    agent: Agent,
    command: AdmittedAgentCommand,
    tombstones: Vec<RetainedDirectoryTombstone>,
    context: OperationContext,
    runtime: RuntimeIdentity,
    handle: RuntimeHandle,
}

/// Build the admitted Revive fixture in this synchronous frame.
fn conflict_fixture() -> LocalBoxFuture<'static, ConflictFixture> {
    Box::pin(admit_conflict_fixture())
}

async fn admit_conflict_fixture() -> ConflictFixture {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = format!("b3_publication_conflict_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let at = layer2_core::now_rfc3339();
    let (reviving, lease, agent, command, tombstones) = store.admit_reopen_fixture(&at).await;
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let context = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context.lease, lease);
    let runtime = RuntimeIdentity {
        sandbox_id: reviving.id.to_string(),
        generation: context.runtime_generation,
        home_identity: reviving
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
        boot_id: "b".repeat(32),
    };
    let handle = RuntimeHandle::new(
        reviving
            .retained_runtime_binding()
            .unwrap()
            .runtime_id
            .clone(),
    );
    ConflictFixture {
        client,
        database,
        store,
        at,
        reviving,
        lease,
        agent,
        command,
        tombstones,
        context,
        runtime,
        handle,
    }
}

async fn verify_revive_publication_conflict(conflict: PublicationConflict) {
    let ConflictFixture {
        client,
        database,
        store,
        at,
        reviving,
        lease,
        agent,
        command,
        tombstones,
        context,
        runtime,
        handle,
    } = conflict_fixture().await;
    let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        runtime.clone(),
        false,
    ));
    let worker = retained_fixture_worker(store.clone(), adapter.clone()).await;
    let observed = adapter.status().unwrap();
    let phases = store.sandbox_phases("reviving");
    let now = phases.server_time_ms().await.unwrap();
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &lease,
        runtime.clone(),
        &agent,
        tombstones.clone(),
        now,
    );
    let dispatch = placed_dispatch(
        &store, &context, &worker, &reviving, &handle, &observed, batch,
    );
    // The receiver fixture's type is private to its module, so this closure is
    // the synchronous frame that builds and pins the held conflicting write.
    let hold_conflicting_write = || {
        Box::pin(adapter.before_releasing_reply(async {
            match conflict {
                PublicationConflict::Metadata => {
                    DurableAgentUpdateRecorder::new(store.clone())
                        .record_update(
                            &agent.id,
                            agent.conversation.runtime_generation.unwrap(),
                            &mut AgentMessageAssembly::default(),
                            &ConversationUpdate::Said(SessionUpdate::AvailableCommandsUpdate(
                                AvailableCommandsUpdate::new(Vec::new()),
                            )),
                            at.clone(),
                        )
                        .await
                        .unwrap();
                    let updated = store.get_agent(&agent.id).await.unwrap().unwrap();
                    assert!(updated.revision > agent.revision);
                    assert!(updated.conversation.last_seq > agent.conversation.last_seq);
                }
                PublicationConflict::Parent => {
                    let changed = store
                        .as_ref()
                        .clone()
                        .enable_agent_ownership("fixture-retirement".into())
                        .await
                        .unwrap()
                        .admit_operator_retirement(&reviving, &at)
                        .await
                        .unwrap();
                    assert_eq!(changed.status, SandboxStatus::Retiring);
                    assert!(changed.revision > reviving.revision);
                }
                PublicationConflict::Owner => {
                    let replacement = store.replace_reopen_fixture_owner(&reviving, &lease).await;
                    assert!(replacement.op_fence > lease.op_fence);
                    assert_eq!(replacement.op_id, lease.op_id);
                    assert_eq!(replacement.deadline_at_ms, lease.deadline_at_ms);
                }
            }
        }))
    };
    let conflicting_write = hold_conflicting_write();
    let (reply, ()) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(dispatch, conflicting_write)
    })
    .await
    .expect("the conflicting write must finish while the receiver holds its reply");
    publication_outcome(
        ConflictFixture {
            client,
            database,
            store,
            at,
            reviving,
            lease,
            agent,
            command,
            tombstones,
            context,
            runtime,
            handle,
        },
        conflict,
        &worker,
        &observed,
        reply,
        &|| adapter.executions(),
    )
    .await;
}

/// Start the outcome and retry readback phase from this synchronous frame,
/// after the dispatch and conflicting write have left the stack.
fn publication_outcome<'a>(
    fixture: ConflictFixture,
    conflict: PublicationConflict,
    worker: &'a SandboxWorker,
    observed: &'a RuntimeStatus,
    reply: layer3_adapter::Result<RetainedReviveBatch>,
    executions: &'a dyn Fn() -> usize,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(verify_publication_outcome(
        fixture, conflict, worker, observed, reply, executions,
    ))
}

/// `executions` reads the same receiver fixture's execution counter.
async fn verify_publication_outcome(
    fixture: ConflictFixture,
    conflict: PublicationConflict,
    worker: &SandboxWorker,
    observed: &RuntimeStatus,
    reply: layer3_adapter::Result<RetainedReviveBatch>,
    executions: &dyn Fn() -> usize,
) {
    let ConflictFixture {
        client,
        database,
        store,
        at,
        reviving,
        lease,
        agent,
        command,
        tombstones,
        context,
        runtime,
        handle,
    } = fixture;
    let phases = store.sandbox_phases("reviving");
    let parent = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
    let current_agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    let logs = store.agent_log(&agent.id, 0, 100).await.unwrap();
    let command_id = &command.receipt.envelope.command_id;
    let current_command = store.get_command(command_id).await.unwrap();
    let now = phases.server_time_ms().await.unwrap();
    let result = publication(reply.unwrap(), &store, &context, now, &at).await;
    match conflict {
        PublicationConflict::Metadata => {
            assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
            assert_eq!(parent.in_flight_operation(), Some(&lease));
            assert_eq!(parent.runtime, reviving.runtime);
            assert_eq!(
                current_agent.conversation.conversation_id,
                agent.conversation.conversation_id
            );
            assert_eq!(current_command, Some(command.clone()));
            // The changed participant cannot reuse the pinned batch payload. Refusal
            // happens before the receiver, under the same original operation custody.
            let changed = SandboxWorker::retained_reopen_fixture_batch(
                &lease,
                runtime,
                &current_agent,
                tombstones,
                now,
            );
            assert!(tokio::time::timeout(
                Duration::from_secs(2),
                placed_dispatch(&store, &context, worker, &parent, &handle, observed, changed),
            )
            .await
            .expect("changed participant must be refused before contacting the receiver")
            .is_err());
        }
        PublicationConflict::Parent | PublicationConflict::Owner => {
            assert!(matches!(
                result,
                Ok(Confirmed::StaleFence | Confirmed::Superseded)
            ));
        }
    }
    assert_eq!(executions(), 1);
    assert_eq!(store.get_sandbox(&reviving.id).await.unwrap(), Some(parent));
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(current_agent)
    );
    assert_eq!(store.agent_log(&agent.id, 0, 100).await.unwrap(), logs);
    assert_eq!(
        store.get_command(command_id).await.unwrap(),
        current_command
    );
    client.database(&database).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restored_metadata_conflict_refuses_stale_batch_without_duplicate_effects() {
    verify_revive_publication_conflict(PublicationConflict::Metadata).await;
}

/// The admitted Revive and original command shared by the late-command race
/// and its receipt publication.
struct CommandFixture {
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    commands: mongodb::Collection<mongodb::bson::Document>,
    at: String,
    reviving: Sandbox,
    lease: ActiveOpLease,
    agent: Agent,
    original: AdmittedAgentCommand,
    tombstones: Vec<RetainedDirectoryTombstone>,
    ctx: OperationContext,
    handle: RuntimeHandle,
    runtime: RuntimeIdentity,
}

/// Build the admitted Revive fixture in this synchronous frame.
fn command_fixture() -> LocalBoxFuture<'static, CommandFixture> {
    Box::pin(admit_command_fixture())
}

async fn admit_command_fixture() -> CommandFixture {
    use mongodb::bson::Document;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = format!("b3_concurrent_command_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let commands = client
        .database(&database)
        .collection::<Document>("agent_commands");
    let at = layer2_core::now_rfc3339();
    let (reviving, lease, mut agent, original, tombstones) = store.admit_reopen_fixture(&at).await;
    agent.hydrate_operation_lease(Some(lease.clone()));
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
    CommandFixture {
        client,
        database,
        store,
        commands,
        at,
        reviving,
        lease,
        agent,
        original,
        tombstones,
        ctx,
        handle,
        runtime,
    }
}

pub(super) async fn verify_revive_preserves_concurrently_admitted_command() {
    use mongodb::bson::doc;

    let CommandFixture {
        client,
        database,
        store,
        commands,
        at,
        reviving,
        lease,
        agent,
        original,
        tombstones,
        ctx,
        handle,
        runtime,
    } = command_fixture().await;
    let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        runtime.clone(),
        false,
    ));
    let worker = retained_fixture_worker(store.clone(), adapter.clone()).await;
    let status = adapter.status().unwrap();
    let phases = store.sandbox_phases("reviving");
    let now_ms = phases.server_time_ms().await.unwrap();
    let batch =
        SandboxWorker::retained_reopen_fixture_batch(&lease, runtime, &agent, tombstones, now_ms);
    let dispatch = placed_dispatch(&store, &ctx, &worker, &reviving, &handle, &status, batch);
    // The receiver fixture's type is private to its module, so this closure is
    // the synchronous frame that builds and pins the held late admission.
    let hold_late_admission = || {
        Box::pin(adapter.before_releasing_reply(async {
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
        }))
    };
    let late_admission = hold_late_admission();
    let (receipt, late) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(dispatch, late_admission)
    })
    .await
    .expect("the receiver must hold the batch reply until the second command commits");
    concurrent_command_publication(&store, &ctx, &reviving, &at, receipt, original, late).await;
    assert_eq!(adapter.executions(), 1);
    client.database(&database).drop().await.unwrap();
}

/// Start the receipt publication and command readback from this synchronous
/// frame, after the dispatch and late admission have left the stack.
fn concurrent_command_publication<'a>(
    store: &'a Arc<MongoSandboxStore>,
    ctx: &'a OperationContext,
    reviving: &'a Sandbox,
    at: &'a str,
    receipt: layer3_adapter::Result<RetainedReviveBatch>,
    original: AdmittedAgentCommand,
    late: AdmittedAgentCommand,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(verify_concurrent_command_publication(
        store, ctx, reviving, at, receipt, original, late,
    ))
}

async fn verify_concurrent_command_publication(
    store: &Arc<MongoSandboxStore>,
    ctx: &OperationContext,
    reviving: &Sandbox,
    at: &str,
    receipt: layer3_adapter::Result<RetainedReviveBatch>,
    original: AdmittedAgentCommand,
    late: AdmittedAgentCommand,
) {
    use layer2_core::sandbox::agent_io::AgentResponseStatus;

    let phases = store.sandbox_phases("reviving");
    let publish_ms = phases.server_time_ms().await.unwrap();
    assert_eq!(
        publication(receipt.unwrap(), store, ctx, publish_ms, at)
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
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_publication_conflict_never_reschedules_a_changed_parent() {
    Box::pin(verify_revive_publication_conflict(
        PublicationConflict::Parent,
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_publication_conflict_never_releases_a_replacement_workers_lease() {
    verify_revive_publication_conflict(PublicationConflict::Owner).await;
}

pub(super) async fn verify_c1b_paused_update_replay() {
    use super::harness::Harness;
    use super::lifecycle_queue_tests::b3_mongo_contracts::complete_c1b_retained_revive;
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::SandboxReconciler;
    use crate::store::MongoSandboxStore;
    use axum::{
        body::{to_bytes, Body},
        http::{Method, Request, StatusCode},
    };
    use cma_core_store::CoreStore;
    use layer1_public::rest::{hierarchy_router, HierarchyState};
    use layer2_core::sandbox::{
        FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxRuntimeUpdateService,
        WorkspaceService,
    };
    use mongodb::bson::{doc, Document};
    use serde_json::{json, Value};
    use tower::ServiceExt as _;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("b3_c1b_pinned_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let paused = store.seed_retained_paused_sandbox("sbx_c1b_update").await;
    assert!(paused.runtime_update_request().is_none());
    let shard = layer2_core::sandbox_shard_id(paused.id.as_str());
    let placed = client
        .database(&name)
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": paused.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(shard)}},
        )
        .await
        .unwrap();
    assert_eq!(placed.matched_count, 1);
    let routing = DispatchRouting::fixture();
    store
        .install_sandbox_admission_routing(routing.clone())
        .unwrap();
    let original = paused.retained_runtime_binding().unwrap();
    let target = format!("ghcr.io/fixture/runtime@sha256:{}", "b".repeat(64));
    let newer = format!("ghcr.io/fixture/runtime@sha256:{}", "c".repeat(64));
    let router = |store: Arc<MongoSandboxStore>, operations: cma_core_store::CoreStore, latest| {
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

    let operations = crate::store::open_operation_ledger(&client, &name)
        .await
        .unwrap();
    let first = router(store.clone(), operations, target.clone())
        .oneshot(call(Method::POST, paused.owner.clone()))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    let first = to_bytes(first.into_body(), 64 * 1024).await.unwrap();
    let view: Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(view["status"], "paused");
    assert_eq!(view["runtime_update"]["state"], "queued");
    assert_eq!(
        view["runtime_update"]["current_version"],
        original.runtime_version
    );
    assert_eq!(view["runtime_update"]["target_version"], target);

    let queued = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(queued.status, SandboxStatus::Paused);
    let request = queued.runtime_update_request().unwrap();
    assert_eq!(request.target_version, target);
    assert!(request.started_at.is_none());
    assert!(queued.in_flight_operation().is_none());

    // Scoped maintenance admits Op 7 from the durable request returned by POST.
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let reconciler = SandboxReconciler::new(
        store.clone(),
        harness.adapter,
        Arc::new(harness.policy),
        "test".into(),
    )
    .with_dispatch_routing(routing.clone(), store.clone(), false);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !reconciler.run_due(SystemTime::now()).await.unwrap() {}
    })
    .await
    .expect("scoped reconciliation must finish admitting the update");

    let admitted = store.get_sandbox(&paused.id).await.unwrap().unwrap();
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
    assert_eq!(admitted.runtime_update_request(), Some(request));
    assert_eq!(admitted.retained_runtime_binding(), Some(original));
    assert_eq!(admitted.lifecycle.home, paused.lifecycle.home);
    assert_eq!(admitted.profile, paused.profile);

    let restarted_client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let restarted_store = Arc::new(
        MongoSandboxStore::open(&restarted_client, &name)
            .await
            .unwrap(),
    );
    restarted_store
        .install_sandbox_admission_routing(routing)
        .unwrap();
    let operations = crate::store::open_operation_ledger(&restarted_client, &name)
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
    assert_eq!(observed["status"], "reviving");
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
    // The original-image Revive commits and its publisher admits the pinned
    // target under the same request, even after the owner route restarted.
    let rotating = complete_c1b_retained_revive(restarted_store.clone(), &replay, &admitted).await;
    let update = restarted_store
        .read_admitted_sandbox_operation(&paused.id, shard)
        .await
        .unwrap()
        .expect("Op 7 publication must admit the pinned target");
    assert_eq!(
        update.lease.op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::UpdateSandboxImage
    );
    assert_eq!(update.lease.op_fence, replay.lease.op_fence + 1);
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(rotating.in_flight_operation(), Some(&update.lease));
    assert_eq!(rotating.pending_followup_update(), None);
    assert_eq!(
        rotating.admitted_runtime_update_target(),
        Some(target.as_str())
    );
    assert_eq!(
        rotating.lifecycle.rollback_image.as_deref(),
        Some(original.runtime_version.as_str())
    );
    assert_eq!(rotating.lifecycle.home, paused.lifecycle.home);
    let (_, pinned) = restarted_store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &update)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pinned.target_image, target);
    assert_eq!(pinned.original.runtime_version, original.runtime_version);
    assert_eq!(rotating.runtime.as_ref(), Some(&pinned.original));
    client.database(&name).drop().await.unwrap();
}

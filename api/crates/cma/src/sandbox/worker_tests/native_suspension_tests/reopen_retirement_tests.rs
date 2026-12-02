use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use layer2_core::{OperationClaim, OperationReservation, OperationStore};
use serde_json::Value;
use tower::ServiceExt;

pub(super) struct Operations;

#[async_trait::async_trait]
impl OperationStore for Operations {
    async fn reserve(&self, _: &OperationClaim) -> Result<OperationReservation, StoreError> {
        Ok(OperationReservation::Acquired)
    }

    async fn complete(&self, _: &OperationClaim, _: Vec<u8>) -> Result<(), StoreError> {
        Ok(())
    }
}

pub(super) fn hierarchy_state(fixture: &Fixture) -> layer1_public::rest::HierarchyState {
    use layer1_public::rest::HierarchyState;
    use layer2_core::sandbox::{HierarchyReadService, WorkspaceService};
    HierarchyState::new(
        SandboxService::new(
            fixture.harness.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
            fixture.harness.policy.clone(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(
            fixture.harness.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
        ),
        HierarchyReadService::new(fixture.harness.store.clone()),
        Arc::new(Operations),
    )
}

async fn public_call(
    app: &Router,
    id: &SandboxId,
    method: Method,
    subject: &str,
    expected: StatusCode,
) -> Value {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/api/v1/sandboxes/{id}"))
        .header("Idempotency-Key", uuid::Uuid::new_v4().to_string())
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(SubjectId::new(subject)));
    request.extensions_mut().insert(Authorization::new([
        Capability::UseOwnSandboxes,
        Capability::DeleteOwnSandbox,
    ]));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

struct RefusingReopen {
    receiver: layer3_adapter::wire::v4::RuntimeIdentity,
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl SandboxAdapter for RefusingReopen {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        Default::default()
    }

    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("retained reopen cannot allocate a replacement")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("retained reopen cannot delete the original")
    }

    async fn resources(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("retained reopen does not use resource readings")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("retained reopen must use the fenced batch")
    }

    async fn runtime_status(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeStatus> {
        SandboxWorker::retained_reopen_fixture_runtime(self.receiver.clone(), false).status()
    }

    async fn restore_and_reopen_batch(
        &self,
        _: &RuntimeHandle,
        request: &layer3_adapter::wire::v4::RestoreAndReopenBatchRequest,
    ) -> layer3_adapter::Result<layer3_adapter::wire::v4::RestoreAndReopenBatchResponse> {
        assert_eq!(request.provenance.as_ref().unwrap().runtime, self.receiver);
        assert_eq!(request.request.agents.len(), 1);
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(layer3_adapter::AdapterError::Rejected(
            "fixture retained conversation rejected".into(),
        ))
    }
}

async fn fenced_refused_reopen_then_retire(inactivity: bool) {
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
    use crate::sandbox::worker_tests::lifecycle_queue_tests::{
        b3_mongo_contracts::retained_worker,
        retained_provider_fixture::{retained_dispatch_fixture_scope, retained_fixture_scope},
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::agent_io::{
        AgentCommandStore, AgentResponseStatus, CommandFailureCode,
    };
    use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
    use layer2_core::sandbox::{SandboxEventKind, SandboxReviveFailureClass};
    use layer3_adapter::RuntimeTransitionAction;
    use layer3_adapter::{wire::v4::RuntimeIdentity, AdapterError};

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(
        store
            .enable_agent_ownership("fixture-retirement-local".into())
            .await
            .unwrap(),
    );
    let (native, reopening, ctx, agent) = fenced_reopen_with_provider(&store, inactivity).await;
    let app = mongo_hierarchy(store.clone()).await;
    let command = store
        .reserve_retained_reopen_fixture_command(&reopening, &agent)
        .await;
    let owner = reopening.owner.as_str();
    let before = public_call(&app, &reopening.id, Method::GET, owner, StatusCode::OK).await;
    let runtime = RuntimeIdentity {
        sandbox_id: reopening.id.to_string(),
        generation: ctx.runtime_generation,
        home_identity: reopening
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
        boot_id: "b".repeat(32),
    };
    let handle = RuntimeHandle::new(&reopening.retained_runtime_binding().unwrap().runtime_id);
    let source = crate::sandbox::runtime_attachment::retained_runtime_request(
        &reopening,
        reopening.retained_runtime_binding().unwrap(),
        "test",
    )
    .unwrap();
    let key = ctx.keys().supervisor_operation_key("revive.resume");
    let resume = native
        .adapter
        .prepare_runtime_transition(&source, key.as_str(), RuntimeTransitionAction::Resume)
        .await
        .unwrap();
    assert_eq!(
        store
            .retained_transition_permit(&ctx, &reopening, Some(&resume))
            .await
            .unwrap(),
        Confirmed::Applied(Some(resume)),
    );
    let adapter = Arc::new(RefusingReopen {
        receiver: runtime.clone(),
        calls: AtomicUsize::new(0),
    });
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let observed = adapter.runtime_status(&handle).await.unwrap();
    let phases = store.sandbox_phases("reviving");
    let now_ms = phases.server_time_ms().await.unwrap();
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &ctx.lease,
        runtime,
        &agent,
        Vec::new(),
        now_ms,
    );
    assert!(matches!(
        retained_dispatch_fixture_scope(
            &store,
            &ctx,
            worker.dispatch_retained_reopen(&store, &ctx, &reopening, &handle, &observed, batch),
        ).await,
        Err(AdapterError::Rejected(message)) if message == "fixture retained conversation rejected"
    ));
    assert_eq!(adapter.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert!(matches!(
        phases
            .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Applied(_),
    ));

    let current = store.get_sandbox(&reopening.id).await.unwrap().unwrap();
    let admission_events = store.sandbox_events(&reopening.id, 0, 30).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(reopening.id.as_str());
    let fenced = store
        .read_admitted_sandbox_operation(&reopening.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fenced.lease.op_fence, ctx.lease.op_fence);
    assert_eq!(fenced.lease.phase, OpExecPhase::FencingRollback);
    let rollback_worker = retained_worker(store.clone(), native.adapter.clone()).await;
    let receipt = retained_fixture_scope(
        &store,
        &fenced,
        "fixture-version",
        rollback_worker.fence_retained_revive_for_rollback(&store, &fenced, &current),
    )
    .await
    .unwrap()
    .unwrap();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let custody =
        MongoSandboxStore::retained_revive_fixture_custody(&client, database.name()).await;
    let at = layer2_core::now_rfc3339();
    assert_eq!(
        receipt
            .publish(&store, &custody, &fenced, RollbackCause::EffectRefused, &at)
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let paused = store.get_sandbox(&reopening.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.home, reopening.lifecycle.home);
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    let durable = store
        .get_command(&command.receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(durable.receipt, command.receipt);
    assert_eq!(durable.status, AgentResponseStatus::Failed);
    assert_eq!(
        durable.work.failure.unwrap().code,
        CommandFailureCode::RuntimeUnavailable
    );

    // Historical workers published a terminal parent failure for this refusal.
    // Preserve replay of that exact parent and its original admission history.
    let (history_db, history) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let history = Arc::new(history);
    let mut failed = current;
    let failure = SandboxReviveFailureClass::RestoreFailed
        .typed_failure("fixture retained conversation rejected");
    failed.lifecycle.paused_notice = None;
    failed.work.settle(at.clone());
    failed
        .transition(SandboxStatus::Failed, at.clone(), Some(failure.clone()))
        .unwrap();
    failed.revision = 1;
    history.create_sandbox(failed.clone()).await.unwrap();
    for event in admission_events {
        history
            .append_sandbox_event(&failed.id, event.appended_at, event.kind)
            .await
            .unwrap();
    }
    history
        .append_sandbox_event(&failed.id, at, SandboxEventKind::Failed { failure })
        .await
        .unwrap();
    assert_eq!(
        history.get_sandbox(&failed.id).await.unwrap(),
        Some(failed.clone())
    );
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert_eq!(failed.failure.as_ref().unwrap().class, "restore_failed");
    assert_eq!(failed.lifecycle.home, reopening.lifecycle.home);
    let historical_app = mongo_hierarchy(history).await;
    let body = public_call(
        &historical_app,
        &failed.id,
        Method::GET,
        owner,
        StatusCode::OK,
    )
    .await;
    public_call(
        &historical_app,
        &failed.id,
        Method::GET,
        "other",
        StatusCode::NOT_FOUND,
    )
    .await;
    assert!(body["lifecycle"].get("failed_operation").is_none());
    let result = &body["lifecycle"]["result"];
    assert_eq!(result["state"], "failed");
    assert_eq!(result["code"], "lifecycle_failed");
    assert_eq!(result["continuing"], false);
    assert_eq!(result["actions"], serde_json::json!(["observe", "retire"]));
    assert!(result.get("retry_after_seconds").is_none());
    for key in ["operation_id", "started_at", "result_due_at"] {
        assert_eq!(result[key], before["lifecycle"]["result"][key]);
    }
    let historical_replica = MongoSandboxStore::open(&client, history_db.name())
        .await
        .unwrap();
    let replica = mongo_hierarchy(Arc::new(historical_replica)).await;
    assert_eq!(
        public_call(&replica, &failed.id, Method::GET, owner, StatusCode::OK).await,
        body
    );
    history_db.drop().await.unwrap();
    let replica_store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    assert_eq!(agent.status, AgentStatus::Paused);

    public_call(
        &app,
        &failed.id,
        Method::DELETE,
        "other",
        StatusCode::NOT_FOUND,
    )
    .await;
    let receipt = tokio::time::timeout(
        Duration::from_secs(3),
        public_call(
            &app,
            &failed.id,
            Method::DELETE,
            owner,
            StatusCode::ACCEPTED,
        ),
    )
    .await
    .expect("owner DELETE must acknowledge retirement");
    assert_eq!(receipt["status"], "retiring");
    let retiring = replica_store
        .get_sandbox(&failed.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        retiring.in_flight_operation().unwrap().op_fence,
        ctx.lease.op_fence + 1
    );
    fenced_retirement_finality(&replica_store, &native, &paused, &retiring).await;
    let stopped = replica_store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Deleted);
    assert_eq!(
        stopped.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    database.drop().await.unwrap();
}

async fn fenced_delete_during_reopen(peer: bool) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::sandbox::worker_tests::lifecycle_queue_tests::{
        b3_mongo_contracts::retained_worker,
        retained_provider_fixture::retained_dispatch_fixture_scope,
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::SandboxStore;
    use layer3_adapter::wire::v4::RuntimeIdentity;

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let local = Arc::new(
        store
            .enable_agent_ownership("fixture-retirement-local".into())
            .await
            .unwrap(),
    );
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let remote = Arc::new(
        MongoSandboxStore::open(&client, database.name())
            .await
            .unwrap()
            .enable_agent_ownership("fixture-retirement-peer".into())
            .await
            .unwrap(),
    );
    let dispatch_store = if peer { &remote } else { &local };
    let at = layer2_core::now_rfc3339();
    let (native, reviving, admitted, agent) = fenced_reopen_with_provider(&local, false).await;
    let ctx = if peer {
        claim_reopen_from_peer(&database, &remote, &admitted).await
    } else {
        admitted
    };
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    assert_eq!(
        dispatch_store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap(),
        Some(ctx.clone()),
    );
    let reviving = dispatch_store
        .get_sandbox(&reviving.id)
        .await
        .unwrap()
        .unwrap();
    let handle = RuntimeHandle::new(&reviving.retained_runtime_binding().unwrap().runtime_id);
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
    let worker = retained_worker(dispatch_store.clone(), adapter.clone()).await;
    let observed = adapter.status().unwrap();
    let phases = remote.sandbox_phases("reviving");
    let now_ms = phases.server_time_ms().await.unwrap();
    let batch = reopen_batch(&ctx, runtime, &agent, Vec::new(), now_ms);
    let app = mongo_hierarchy(local.clone()).await;
    let dispatch = retained_dispatch_fixture_scope(
        dispatch_store,
        &ctx,
        worker.dispatch_retained_reopen(dispatch_store, &ctx, &reviving, &handle, &observed, batch),
    );
    let (reply, retiring) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            dispatch,
            adapter.before_releasing_reply(async {
                assert_eq!(
                    remote.get_agent(&agent.id).await.unwrap().as_ref(),
                    Some(&agent),
                );
                assert_eq!(
                    phases
                        .claim_expired_operation(&ctx, "fixture-racing-member", ctx.owner_epoch + 1)
                        .await
                        .unwrap(),
                    Confirmed::Superseded,
                );
                let owner = reviving.owner.as_str();
                let observing =
                    public_call(&app, &reviving.id, Method::GET, owner, StatusCode::OK).await;
                assert_eq!(
                    observing["lifecycle"]["result"]["actions"],
                    serde_json::json!(["observe", "retire"])
                );
                public_call(
                    &app,
                    &reviving.id,
                    Method::DELETE,
                    "other",
                    StatusCode::NOT_FOUND,
                )
                .await;
                let receipt = tokio::time::timeout(
                    Duration::from_secs(3),
                    public_call(
                        &app,
                        &reviving.id,
                        Method::DELETE,
                        owner,
                        StatusCode::ACCEPTED,
                    ),
                )
                .await
                .expect("owner DELETE must complete while the receiver reply is held");
                assert_eq!(receipt["status"], "retiring");
                remote.get_sandbox(&reviving.id).await.unwrap().unwrap()
            })
        )
    })
    .await
    .expect("owner DELETE and the stale reply must both complete");
    let publish_ms = phases.server_time_ms().await.unwrap();
    let ignored = tokio::time::timeout(
        Duration::from_secs(if peer { 5 } else { 3 }),
        reply
            .unwrap()
            .publish(dispatch_store, &ctx, publish_ms, &at),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(matches!(
        ignored,
        Confirmed::StaleFence | Confirmed::Superseded
    ));
    assert_eq!(adapter.executions(), 1);
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    assert_eq!(
        retiring.operation_lease().unwrap().op_fence,
        ctx.lease.op_fence + 1
    );
    assert_eq!(retiring.lifecycle.home, reviving.lifecycle.home);
    let closed = remote.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(closed.status, AgentStatus::Deleted);
    assert_eq!(closed.worktree_id, agent.worktree_id);
    assert_eq!(
        closed.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        remote.get_sandbox(&reviving.id).await.unwrap(),
        Some(retiring.clone())
    );
    fenced_retirement_finality(&remote, &native, &reviving, &retiring).await;
    database.drop().await.unwrap();
}

async fn claim_reopen_from_peer(
    database: &mongodb::Database,
    peer: &crate::store::MongoSandboxStore,
    incumbent: &crate::sandbox::worker::fenced_timeout::OperationContext,
) -> crate::sandbox::worker::fenced_timeout::OperationContext {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use mongodb::bson::{doc, Document};

    let phases = peer.sandbox_phases("reviving");
    let now = phases.server_time_ms().await.unwrap();
    let rows = database.collection::<Document>("sandboxes");
    let expiry = rows
        .update_one(
            doc! {
                "_id": incumbent.resource_id(),
                "owner_epoch": i64::try_from(incumbent.owner_epoch).unwrap(),
                "op_lease": mongodb::bson::serialize_to_bson(&incumbent.lease).unwrap(),
            },
            doc! {"$set": {"op_lease.lease_until_ms": now - 1}},
        )
        .await
        .unwrap();
    assert_eq!(expiry.modified_count, 1);
    let expired = peer
        .read_admitted_sandbox_operation(
            &incumbent.sandbox_id,
            layer2_core::sandbox_shard_id(incumbent.resource_id()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(expired.lease.lease_until_ms, now - 1);
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&expired, "fixture-retirement-peer", expired.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the peer must acquire the expired claim");
    };
    assert_eq!(successor.lease.owner_member, "fixture-retirement-peer");
    assert_ne!(successor.lease.owner_member, incumbent.lease.owner_member);
    assert_eq!(successor.owner_epoch, incumbent.owner_epoch + 1);
    assert_eq!(successor.lease.op_id, incumbent.lease.op_id);
    assert_eq!(successor.lease.op_fence, incumbent.lease.op_fence + 1);
    assert_eq!(
        successor.lease.originating_fence(),
        incumbent.lease.originating_fence()
    );
    assert_eq!(
        successor.lease.deadline_at_ms,
        incumbent.lease.deadline_at_ms
    );
    successor
}

fn reopen_batch(
    ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
    runtime: layer3_adapter::wire::v4::RuntimeIdentity,
    agent: &layer2_core::sandbox::Agent,
    tombstones: Vec<layer3_adapter::wire::v4::RetainedDirectoryTombstone>,
    now_ms: i64,
) -> crate::sandbox::worker::lifecycle::reopen_owned::RetainedReopenBatch {
    use crate::sandbox::worker::lifecycle::reopen_owned::{
        ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
    };
    use layer3_adapter::wire::v4::{AgentProcessPlan, CredentialPlan, ReopenAgent};
    use layer3_adapter::{AgentSlot, ConversationId, RuntimeCredential};

    RetainedReopenBatch::new(
        ReopenAuthority {
            lease: &ctx.lease,
            originating_fence: ctx.lease.originating_fence(),
            owner_epoch: ctx.owner_epoch,
            runtime,
            attempt: ReopenAttempt::Revive,
            now_ms,
        },
        CredentialPlan {
            value: RuntimeCredential::new(""),
            custody_generation: None,
            github_route: None,
        },
        tombstones,
        vec![(
            agent,
            ReopenAgent {
                agent_id: AgentSlot::new(agent.id.as_str()),
                conversation_id: ConversationId::new(
                    agent.conversation.conversation_id.clone().unwrap(),
                ),
                cwd: "/home/test/work".into(),
                home: "/home/test/agent".into(),
                launch: AgentProcessPlan {
                    program: "fixture-agent".into(),
                    args: Vec::new(),
                    env: Default::default(),
                },
            },
        )],
    )
    .unwrap()
}

async fn fenced_reopen_with_provider(
    store: &Arc<crate::store::MongoSandboxStore>,
    inactivity: bool,
) -> (
    fixture::NativeFixture,
    Sandbox,
    crate::sandbox::worker::fenced_timeout::OperationContext,
    layer2_core::sandbox::Agent,
) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::sandbox::worker_tests::lifecycle_queue_tests::{
        b3_mongo_contracts::retained_worker, retained_provider_fixture::retained_fixture_scope,
    };
    use layer2_core::sandbox::store::{
        InactivityPauseCause, SandboxInactivityPauseRequest, SandboxMaintenanceOutcome,
        SandboxMaintenanceStore, SandboxStore, WorktreeStore,
    };
    use layer2_core::sandbox::{
        AgentEffect, AgentWorkReceipt, SandboxCredentialSource, Worktree, WorktreeStatus,
    };

    let mut active = crate::store::MongoSandboxStore::retained_pause_fixture_sandbox();
    let key_sha256 = "c".repeat(64);
    let credential = active.credential.current.as_mut().unwrap();
    credential.provider_key_id = format!("provided-{key_sha256}");
    credential.provider_state_version = 1;
    credential.expires_at.clear();
    active.credential.source = SandboxCredentialSource::Provided { key_sha256 };
    active.profile.always_on = Some(false);
    let native = fixture::NativeFixture::new(&mut active).await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    store.create_sandbox(active.clone()).await.unwrap();
    let now = SystemTime::now();
    let opened_at = if inactivity {
        now - Duration::from_secs(901)
    } else {
        now
    };
    let mut agent = lifecycle_queue_tests::ready_agent(&active, opened_at);
    agent.conversation.conversation_id = Some(uuid::Uuid::new_v4().to_string());
    agent.conversation.runtime_generation = active.runtime.as_ref().unwrap().provision_generation;
    agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::OpenConversation,
        operation_id: "fixture-original-agent".into(),
        request_sha256: "a".repeat(64),
        completed_at: rfc3339_at(opened_at),
    });
    let workspace = lifecycle_recovery_tests::workspace_for(&agent, opened_at);
    let worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: active.id.clone(),
        owner: active.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "fixture-branch".into(),
        base_commit: workspace.resolved_commit.clone().unwrap(),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };
    store.create_workspace(workspace).await.unwrap();
    store.create_worktree(worktree).await.unwrap();
    store
        .insert_retained_history_fixture(&mut agent, &rfc3339_at(opened_at))
        .await;
    let pause = if inactivity {
        assert_eq!(
            store
                .schedule_inactivity_pause(SandboxInactivityPauseRequest {
                    sandbox_id: active.id.clone(),
                    requested_at: rfc3339_at(now),
                    pause_after_seconds: 900,
                    auto_pause_enabled: true,
                    expected_policy_revision: None,
                    cause: InactivityPauseCause::Inactivity,
                })
                .await
                .unwrap(),
            SandboxMaintenanceOutcome::Scheduled,
        );
        let shard = layer2_core::sandbox_shard_id(active.id.as_str());
        store
            .read_admitted_sandbox_operation(&active.id, shard)
            .await
            .unwrap()
            .unwrap()
    } else {
        store.admit_updated_sandbox_pause_fixture(&active).await
    };
    let worker = retained_worker(store.clone(), native.adapter.clone()).await;
    let publication = retained_fixture_scope(
        store,
        &pause,
        "fixture-version",
        worker.execute_retained_pause(store, &pause),
    );
    tokio::pin!(publication);
    let receipt = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            () = async {
                loop {
                    if native.api.state.lock().unwrap().rows[api::MEMBER]["spec"]["operatingMode"]
                        == "Suspended"
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            } => {}
            result = &mut publication => panic!("Pause finished before Pod disappearance: {:?}", result.err()),
        }
        assert!(native.api.state.lock().unwrap().rows.remove(api::POD).is_some());
        publication.await.unwrap()
    }).await.expect("the numbered Pause must settle");
    assert_eq!(
        worker
            .publish_admitted_pause(store, &pause, receipt, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let paused = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    let ctx = store
        .admit_updated_sandbox_revive_fixture(&paused, "fixture-member", 1)
        .await;
    let reviving = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert!(revive_admitted(&reviving));
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Paused);
    (native, reviving, ctx, agent)
}

async fn mongo_hierarchy(store: Arc<crate::store::MongoSandboxStore>) -> Router {
    use layer1_public::rest::HierarchyState;
    use layer2_core::sandbox::{HierarchyReadService, WorkspaceService};

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let profiles = Arc::new(InMemoryProfileStore::default());
    layer1_public::rest::hierarchy_router(HierarchyState::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            harness.policy,
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles),
        HierarchyReadService::new(store),
        Arc::new(Operations),
    ))
}

async fn fenced_retirement_finality(
    store: &crate::store::MongoSandboxStore,
    native: &fixture::NativeFixture,
    before: &Sandbox,
    retiring: &Sandbox,
) {
    use crate::outbox::home::{tests::settle_claimed_home, HomeReleaseFailure};
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::{CompensationDebtKind, OutboxStatus};

    let lease = retiring.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert!(retiring.work.lease.is_none());
    let request = |now_ms| RetireRequest {
        sandbox_id: &retiring.id,
        owner: &retiring.owner,
        op_id: &lease.op_id,
        member: "fixture-retirement-peer",
        now_ms,
    };
    let now_ms = store
        .sandbox_phases("retiring")
        .server_time_ms()
        .await
        .unwrap();
    let replayed = store.seal_retirement(&request(now_ms)).await.unwrap();
    let RetirementOutcome::Replayed(receipt) = replayed else {
        panic!("owner DELETE must persist one replayable seal");
    };
    assert_eq!(receipt.op_fence, lease.op_fence);
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let retention = Duration::from_secs(60);
    assert_eq!(
        store
            .publish_retirement(&target, now_ms, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );
    let outbox = store.outbox_debts();
    let buckets = [layer2_core::sandbox_shard_id(retiring.id.as_str())];
    let next_home = |now| {
        let outbox = &outbox;
        async move {
            outbox
                .due_in(&buckets, now, 10)
                .await
                .unwrap()
                .into_iter()
                .find(|debt| debt.kind == CompensationDebtKind::HomeStorageRelease)
                .expect("the exact original Home must remain pending")
        }
    };
    let home_debt = next_home(now_ms).await;
    let DebtPayload::Home(ref recorded) = home_debt.payload else {
        panic!("the confirmed retained Home must be released");
    };
    let original = before.lifecycle.home.as_ref().unwrap();
    assert_eq!(recorded.home, original.request);
    assert_eq!(recorded.receipt, original.receipt);
    let first_delete = {
        let mut state = native.api.state.lock().unwrap();
        assert!(state.rows.contains_key(&native.claim_path));
        assert!(state.rows.contains_key(api::MEMBER));
        assert!(state.rows.contains_key(api::VOLUME));
        state.lose_member_delete = true;
        let observer = store.clone();
        let original = original.clone();
        let id = before.id.clone();
        state.before_delete = Some(Box::new(move || {
            let observer = observer.clone();
            let original = original.clone();
            let id = id.clone();
            Box::pin(async move {
                let parent = observer.get_sandbox(&id).await.unwrap().unwrap();
                assert_eq!(parent.status, SandboxStatus::Retiring);
                assert_eq!(parent.lifecycle.home.as_ref(), Some(&original));
                assert!(!original.released);
            })
        }));
        state.calls.len()
    };
    let release = retirement_case6::faults::RecordingRetirementProvider::home_release_for(
        native.adapter.clone(),
        &home_debt,
    );
    let ClaimOutcome::Claimed(first) = outbox
        .claim_in(
            &home_debt,
            "fixture-original-cleanup",
            now_ms,
            now_ms + 60_000,
        )
        .await
        .unwrap()
    else {
        panic!("first cleanup must acquire the original Home");
    };
    let Err(HomeReleaseFailure::Retry(error)) =
        settle_claimed_home(&release, &home_debt, &first, &|| true).await
    else {
        panic!("the applied delete's lost reply must leave this debt pending");
    };
    let retry_at = mongodb::bson::DateTime::now().timestamp_millis();
    assert_eq!(
        outbox
            .finish_claim(
                &first,
                AttemptResult::Retry {
                    next_attempt_at_ms: retry_at,
                    error
                },
                retry_at,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    assert_eq!(
        store
            .publish_retirement(&target, retry_at, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let held = store.get_sandbox(&before.id).await.unwrap().unwrap();
    assert_eq!(held, *retiring);
    assert_eq!(held.lifecycle.home.as_ref(), Some(original));
    assert!(!held.lifecycle.home.unwrap().released);
    {
        let state = native.api.state.lock().unwrap();
        assert!(!state.rows.contains_key(api::MEMBER));
        assert!(!state.rows.contains_key(api::POD));
        assert!(!state.rows.contains_key(api::VOLUME));
    }
    let candidate = next_home(retry_at).await;
    assert_eq!(candidate.debt_key, home_debt.debt_key);
    assert_eq!(candidate.payload, home_debt.payload);
    let ClaimOutcome::Claimed(replacement) = outbox
        .claim_in(
            &candidate,
            "fixture-successor-cleanup",
            retry_at,
            retry_at + 60_000,
        )
        .await
        .unwrap()
    else {
        panic!("the successor must acquire the same durable outbox debt");
    };
    let result = settle_claimed_home(&release, &candidate, &replacement, &|| true)
        .await
        .unwrap();
    assert_eq!(
        outbox
            .finish_claim(&replacement, result, retry_at)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    {
        let state = native.api.state.lock().unwrap();
        let deletes: Vec<_> = state.calls[first_delete..]
            .iter()
            .filter_map(|(method, path)| (method == "DELETE").then_some(path.as_str()))
            .collect();
        assert_eq!(deletes, [native.claim_path.as_str(), api::MEMBER]);
        for path in [
            native.claim_path.as_str(),
            api::MEMBER,
            api::POD,
            api::VOLUME,
        ] {
            assert!(!state.rows.contains_key(path));
        }
    }
    let RetirementPublication::Retired { purge_after } = store
        .publish_retirement(&target, retry_at, retention)
        .await
        .unwrap()
    else {
        panic!("only exact original Home finality may close retirement");
    };
    let done = store.get_sandbox(&before.id).await.unwrap().unwrap();
    assert_eq!(done.status, SandboxStatus::Retired);
    assert!(done.runtime.is_none() && done.lifecycle.suspended_runtime.is_none());
    assert_eq!(done.id, before.id);
    assert_eq!(done.owner, before.owner);
    let released = done.lifecycle.home.as_ref().unwrap();
    assert!(released.released);
    assert_eq!(released.request, original.request);
    assert_eq!(released.receipt, original.receipt);
    assert!(done.work.lease.is_none());
    let pool = released.native_pool.as_ref().unwrap();
    let original_pool = original.native_pool.as_ref().unwrap();
    assert!(pool.cleaned);
    assert_eq!(pool.request, original_pool.request);
    assert_eq!(pool.claim, original_pool.claim);
    assert_eq!(
        store.seal_retirement(&request(retry_at)).await.unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after
        }
    );
}

mod local_lifecycle_tests;

mod k1_mongo {
    use super::*;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn conversation_reopen_rejection_then_owner_delete_converges_after_lost_reply() {
        fenced_refused_reopen_then_retire(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn owner_delete_fences_a_silent_inflight_reopen_and_competing_worker() {
        fenced_delete_during_reopen(false).await;
    }
}

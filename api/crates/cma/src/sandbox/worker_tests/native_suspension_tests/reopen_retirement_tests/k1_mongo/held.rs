use super::*;

pub(in crate::sandbox::worker_tests::native_suspension_tests::reopen_retirement_tests) async fn fenced_delete_during_reopen(
    peer: bool,
) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::sandbox::worker_tests::lifecycle_queue_tests::{
        b3_mongo_contracts::retained_worker,
        retained_provider_fixture::retained_dispatch_fixture_scope,
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::{AgentLogStore, SandboxStore};
    use layer3_adapter::wire::v4::RuntimeIdentity;
    use mongodb::bson::{doc, Document};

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
    let (native, reviving, admitted, agent) =
        fenced_reopen_with_provider(&database, &local, false).await;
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
    let agents = database.collection::<Document>("agents");
    let child_identity = doc! { "_id": agent.id.as_str() };
    let dispatch = retained_dispatch_fixture_scope(
        dispatch_store,
        &ctx,
        worker.dispatch_retained_reopen(dispatch_store, &ctx, &reviving, &handle, &observed, batch),
    );
    let (reply, sealed) = tokio::time::timeout(Duration::from_secs(10), async {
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
                let retiring = remote.get_sandbox(&reviving.id).await.unwrap().unwrap();
                let sealed_child = remote.get_agent(&agent.id).await.unwrap().unwrap();
                assert_eq!(sealed_child.status, AgentStatus::Deleted);
                let sealed_row = agents
                    .find_one(child_identity.clone())
                    .await
                    .unwrap()
                    .unwrap();
                let sealed_log = remote.agent_log(&agent.id, 0, 200).await.unwrap();
                assert_eq!(sealed_log.len() as u64, sealed_child.conversation.last_seq);
                (
                    retiring,
                    sealed_child,
                    sealed_row,
                    sealed_log,
                    tokio::time::Instant::now(),
                )
            })
        )
    })
    .await
    .expect("owner DELETE and the stale reply must both complete");
    let (retiring, sealed_child, sealed_row, sealed_log, released_at) = sealed;
    let publish_ms = phases.server_time_ms().await.unwrap();
    let ignored = tokio::time::timeout_at(
        released_at + Duration::from_secs(if peer { 5 } else { 3 }),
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
    assert_eq!(closed, sealed_child);
    assert_eq!(
        agents.find_one(child_identity).await.unwrap(),
        Some(sealed_row)
    );
    assert_eq!(
        remote.agent_log(&agent.id, 0, 200).await.unwrap(),
        sealed_log
    );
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
            github_public_only: false,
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

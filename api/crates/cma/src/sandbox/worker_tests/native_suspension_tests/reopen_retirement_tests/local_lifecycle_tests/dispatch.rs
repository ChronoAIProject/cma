use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::lifecycle::native_pause_revive::RetainedReviveBatch;
use crate::sandbox::worker::lifecycle::reopen_owned::RetainedReopenBatch;
use crate::sandbox::worker::SandboxWorker;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::{
    retained_dispatch_fixture_scope, retained_dispatch_fixture_scope_with_validity,
};
use crate::store::MongoSandboxStore;
use futures_util::future::LocalBoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{AdapterError, RuntimeHandle, RuntimeStatus};
use mongodb::bson::{doc, Document};
use std::future::Future;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn peer_reopen_observes_renewal_of_a_short_initial_lease() {
    use layer2_core::sandbox::store::{AgentStore, SandboxStore};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let peer = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("reopen_short_lease_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let readback = MongoSandboxStore::open(&peer, &name).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let (reviving, _, agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let phases = readback.sandbox_phases("reviving");
    let now_ms = phases.server_time_ms().await.unwrap();
    let expires = now_ms + 3_000;
    let sandboxes = peer.database(&name).collection::<Document>("sandboxes");
    assert_eq!(
        sandboxes
            .update_one(
                doc! {"_id": reviving.id.as_str()},
                doc! {"$set": {"op_lease.lease_until_ms": expires}},
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    let mut expected_lease = reviving.in_flight_operation().unwrap().clone();
    expected_lease.lease_until_ms = expires;
    let ctx = readback
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease, expected_lease);
    let reviving = readback.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(reviving.in_flight_operation(), Some(&ctx.lease));
    assert_eq!(ctx.lease.lease_until_ms, expires);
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
    let handle = RuntimeHandle::new(&reviving.retained_runtime_binding().unwrap().runtime_id);
    let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        runtime.clone(),
        false,
    ));
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let observed = adapter.status().unwrap();
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &ctx.lease, runtime, &agent, tombstones, now_ms,
    );
    // Both race operands are boxed in synchronous frames before the boxed
    // timeout/join phase takes them, so this scenario keeps only pointers.
    let dispatch = dispatch_placed_for(
        &store,
        &ctx,
        Duration::from_secs(10),
        reopen_dispatch(&worker, &store, &ctx, &reviving, &handle, &observed, batch),
    );
    let renewal = boxed(|| {
        adapter.before_releasing_reply(async {
            let renewed_at = phases.server_time_ms().await.unwrap();
            let Confirmed::Applied(renewed) = phases
                .renew_operation_lease(&ctx, renewed_at)
                .await
                .unwrap()
            else {
                panic!("the peer must renew the captured claim before it expires");
            };
            assert_eq!(renewed.op_fence, ctx.lease.op_fence);
            assert_eq!(renewed.owner_member, ctx.lease.owner_member);
            assert!(renewed.lease_until_ms > expires);
            // Let the original expiry pass before releasing the receiver response.
            while phases.server_time_ms().await.unwrap() <= expires {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            phases.server_time_ms().await.unwrap()
        })
    });
    let (dispatched, published_at_ms) = renewal_race(Duration::from_secs(15), dispatch, renewal)
        .await
        .expect("the peer renewal must complete while the original receiver is held")
        .expect("admitted short-lease dispatch must reach the receiver");

    assert!(matches!(
        revive_publication(
            dispatched,
            &store,
            &ctx,
            published_at_ms,
            &layer2_core::now_rfc3339(),
        )
        .await
        .unwrap(),
        Confirmed::Applied(()) | Confirmed::Replayed(())
    ));
    assert_eq!(adapter.executions(), 1);
    let resumed = readback.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        resumed.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn issue_1164_peer_delete_fences_reconnect_and_settings_dispatch() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let peer = mongodb::Client::with_uri_str(&uri).await.unwrap();
    for reply_in_flight in [false, true] {
        peer_delete_ordering(&peer, reply_in_flight).await;
    }
}

fn peer_delete_ordering(peer: &mongodb::Client, reply_in_flight: bool) -> LocalBoxFuture<'_, ()> {
    Box::pin(exercise_peer_delete_ordering(peer, reply_in_flight))
}

async fn exercise_peer_delete_ordering(peer: &mongodb::Client, reply_in_flight: bool) {
    use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::seed_accepted_mint;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{AgentStore, SandboxStore};

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(store);
    let readback = Arc::new(
        MongoSandboxStore::open(peer, database.name())
            .await
            .unwrap()
            .enable_agent_ownership("fixture-retirement-peer".into())
            .await
            .unwrap(),
    );
    let at = layer2_core::now_rfc3339();
    let (reviving, _, agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
    seed_accepted_mint(
        &database,
        &reviving,
        "mint_00000000-0000-4000-8000-000000000036",
    )
    .await;
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let ctx = readback
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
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
    let handle = RuntimeHandle::new(&reviving.retained_runtime_binding().unwrap().runtime_id);
    let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        runtime.clone(),
        false,
    ));
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let observed = adapter.status().unwrap();
    let now_ms = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &ctx.lease, runtime, &agent, tombstones, now_ms,
    );
    let profiles = Arc::new(layer2_core::profiles::store::InMemoryProfileStore::default());
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let service = layer2_core::sandbox::SandboxService::new(
        readback.clone(),
        profiles,
        harness.policy,
        Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    let owner = caller(reviving.owner.as_str(), [Capability::DeleteOwnSandbox]);
    // Retire and dispatch are boxed before either ordering builds its
    // timeout or join; each ordering runs as its own boxed phase.
    let retire = boxed(|| async {
        let retired = delete_sandbox(&service, &owner, &reviving.id)
            .await
            .unwrap();
        assert_eq!(retired.status, SandboxStatus::Retiring);
        let agent = readback.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(agent.status, AgentStatus::Deleted);
        agent
    });
    let dispatch = reopen_dispatch(&worker, &store, &ctx, &reviving, &handle, &observed, batch);
    let terminal = if reply_in_flight {
        let scoped = dispatch_placed(&store, &ctx, dispatch);
        let held = boxed(|| adapter.before_releasing_reply(retire));
        in_flight_ordering(&store, &ctx, scoped, held, now_ms, &at).await
    } else {
        // The stale dispatch stays direct: no receiver scope is installed.
        retire_first_ordering(retire, dispatch).await
    };
    assert_eq!(adapter.executions(), usize::from(reply_in_flight));
    let parent = readback.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(parent.status, SandboxStatus::Retiring);
    let retirement = parent.operation_lease().unwrap();
    assert_eq!(retirement.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(retirement.op_fence, ctx.lease.op_fence + 1);
    let current = readback.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(current, terminal);
    assert_eq!(
        current.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(current.conversation.settings, agent.conversation.settings);
    let agents = database.collection::<Document>("agents");
    assert!(agents
        .find_one(doc! {"_id": agent.id.as_str(), "runtime_attachment": {"$exists": true}})
        .await
        .unwrap()
        .is_none());
    database.drop().await.unwrap();
}

// Synchronous constructors: each builds its child future in its own frame and
// pins it on the heap, so the awaiting scenario keeps only the pointer.

/// Box an operand whose type the scenario cannot name.
fn boxed<'a, F>(construct: impl FnOnce() -> F) -> LocalBoxFuture<'a, F::Output>
where
    F: Future + 'a,
{
    Box::pin(construct())
}

fn reopen_dispatch<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
    runtime: &'a RuntimeHandle,
    observed: &'a RuntimeStatus,
    batch: RetainedReopenBatch,
) -> LocalBoxFuture<'a, layer3_adapter::Result<RetainedReviveBatch>> {
    Box::pin(worker.dispatch_retained_reopen(store, ctx, sandbox, runtime, observed, batch))
}

/// Place an already boxed dispatch in the fixture receiver scope.
fn dispatch_placed<'a, T: 'a>(
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    effect: LocalBoxFuture<'a, T>,
) -> LocalBoxFuture<'a, T> {
    Box::pin(retained_dispatch_fixture_scope(store, ctx, effect))
}

fn dispatch_placed_for<'a, T: 'a>(
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    valid_for: Duration,
    effect: LocalBoxFuture<'a, T>,
) -> LocalBoxFuture<'a, T> {
    Box::pin(retained_dispatch_fixture_scope_with_validity(
        store, ctx, valid_for, effect,
    ))
}

fn delete_sandbox<'a>(
    service: &'a layer2_core::sandbox::SandboxService,
    owner: &'a layer2_core::Caller,
    sandbox_id: &'a layer2_core::SandboxId,
) -> LocalBoxFuture<'a, Result<Sandbox, layer2_core::sandbox::SandboxServiceError>> {
    Box::pin(service.delete(owner, sandbox_id))
}

fn renewal_race<'a, T: 'a, B: 'a>(
    limit: Duration,
    mut dispatch: LocalBoxFuture<'a, layer3_adapter::Result<T>>,
    mut renewal: LocalBoxFuture<'a, B>,
) -> LocalBoxFuture<'a, Result<layer3_adapter::Result<(T, B)>, tokio::time::error::Elapsed>> {
    Box::pin(tokio::time::timeout(limit, async move {
        tokio::select! {
            result = &mut dispatch => match result {
                Ok(dispatched) => Ok((dispatched, renewal.await)),
                Err(error) => Err(error),
            },
            published_at_ms = &mut renewal => dispatch.await.map(|dispatched| (dispatched, published_at_ms)),
        }
    }))
}

fn revive_publication<'a>(
    receipt: RetainedReviveBatch,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    now_ms: i64,
    at: &'a str,
) -> LocalBoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(receipt.publish(store, ctx, now_ms, at))
}

/// Join two boxed operands under one deadline as a boxed phase.
fn held_race<'a, A: 'a, B: 'a>(
    limit: Duration,
    first: LocalBoxFuture<'a, A>,
    second: LocalBoxFuture<'a, B>,
) -> LocalBoxFuture<'a, Result<(A, B), tokio::time::error::Elapsed>> {
    Box::pin(tokio::time::timeout(limit, async move {
        tokio::join!(first, second)
    }))
}

/// Retirement commits while the receiver reply is held; the late receipt is
/// then refused at publication.
fn in_flight_ordering<'a>(
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    scoped: LocalBoxFuture<'a, layer3_adapter::Result<RetainedReviveBatch>>,
    held: LocalBoxFuture<'a, Agent>,
    now_ms: i64,
    at: &'a str,
) -> LocalBoxFuture<'a, Agent> {
    Box::pin(async move {
        let (result, terminal) = held_race(Duration::from_secs(10), scoped, held)
            .await
            .expect("retirement must complete while the receiver reply is held");
        assert!(matches!(
            revive_publication(result.unwrap(), store, ctx, now_ms, at)
                .await
                .unwrap(),
            Confirmed::StaleFence | Confirmed::Superseded
        ));
        terminal
    })
}

/// Retirement commits first; the direct dispatch is refused before it reaches
/// the receiver.
fn retire_first_ordering<'a>(
    retire: LocalBoxFuture<'a, Agent>,
    dispatch: LocalBoxFuture<'a, layer3_adapter::Result<RetainedReviveBatch>>,
) -> LocalBoxFuture<'a, Agent> {
    Box::pin(async move {
        let terminal = retire.await;
        let result = tokio::time::timeout(Duration::from_secs(2), dispatch)
            .await
            .expect("retirement must refuse the dispatch before reaching the receiver");
        assert!(matches!(
            result,
            Err(AdapterError::Rejected(message)) if message == "Op 7 batch lost its admitted authority"
        ));
        terminal
    })
}

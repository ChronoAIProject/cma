use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, PhaseBError};
use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;
use crate::store::runtime_routing::MongoRuntimeRouting;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::SandboxHome;
use mongodb::bson::{doc, Document};
use mongodb::Database;

const DEPLOYMENT: &str = "test";
const IMAGE: &str =
    "registry.example/runtime@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn worker(
    fixture: &ColdFixture,
    routed: &Routed,
    routing: Arc<MongoRuntimeRouting>,
    native_default: bool,
) -> Arc<SandboxWorker> {
    let harness = &fixture.harness;
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = IMAGE.into();
    SandboxWorker::new(
        harness.worker_dependencies(
            Arc::new(fixture.mongo.store.clone()),
            routed.adapter(harness, native_default, "remote-seed", routing, spec),
            harness.credentials.clone(),
        ),
        SandboxWorkerConfig::new(
            &fixture.context.lease.owner_member,
            DEPLOYMENT,
            IMAGE,
            harness.policy.clone(),
        )
        .with_home_policy(Some(home_policy())),
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn historical_unscoped_home_is_refused_before_dispatch_when_native_is_default() {
    let fixture = ColdFixture::open(Vec::new(), None).await;
    let database = fixture
        .mongo
        .client
        .database(&fixture.mongo.rows.namespace().db);
    let store = &fixture.mongo.store;
    let ctx = &fixture.context;
    let routed = Routed::with_authority(&fixture.harness, Arc::new(store.clone()));
    MongoRuntimeRouting::open(&database, DEPLOYMENT, false)
        .await
        .unwrap();
    let routing = MongoRuntimeRouting::open(&database, DEPLOYMENT, true)
        .await
        .unwrap();
    assert_eq!(
        store.begin_cold_create_allocation(ctx).await.unwrap(),
        TransitionOutcome::Applied
    );
    let mut parent = store.read_executing_create(ctx).await.unwrap().unwrap();
    let home = SandboxHome::reserve(&parent.id, home_policy()).unwrap();
    assert!(home.request.scope.is_none() && home.receipt.is_none());
    parent.lifecycle.home = Some(Box::new(home.clone()));
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .save_cold_create_progress(ctx, revision, &parent)
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );

    let refusal = fixture
        .execute(&worker(&fixture, &routed, routing, true))
        .await;
    assert!(
        matches!(refusal.as_ref().err(), Some(PhaseBError::Fatal)),
        "the unscoped Home must be refused, got {:?}",
        refusal.err()
    );
    let row = fixture
        .mongo
        .rows
        .find_one(doc! {"_id": ctx.resource_id()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key("op_create_home_dispatch"));
    assert_eq!(fixture.read().await.lifecycle.home.as_deref(), Some(&home));
    assert_eq!(routed.local.prepare_calls.load(Ordering::SeqCst), 0);
    assert_eq!(routed.remote.prepare_calls.load(Ordering::SeqCst), 0);
    assert!(routed.local.inventory().await.unwrap().is_empty());
    assert!(routed.remote.inventory().await.unwrap().is_empty());
    assert!(fixture
        .harness
        .backend
        .inventory()
        .await
        .unwrap()
        .is_empty());
    assert!(routed.native.inventory().await.unwrap().is_empty());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn historical_local_scoped_home_replays_when_native_becomes_default() {
    let fixture = ColdFixture::open(Vec::new(), None).await;
    let database = fixture
        .mongo
        .client
        .database(&fixture.mongo.rows.namespace().db);
    let store = &fixture.mongo.store;
    let ctx = &fixture.context;
    let routed = Routed::with_authority(&fixture.harness, Arc::new(store.clone()));
    let local_routing = MongoRuntimeRouting::open(&database, DEPLOYMENT, false)
        .await
        .unwrap();
    routed.local.lose_response.store(true, Ordering::SeqCst);
    let local = worker(&fixture, &routed, local_routing, false);
    let interrupted = fixture.execute(&local).await;
    assert!(
        matches!(interrupted.as_ref().err(), Some(PhaseBError::RetryAfter(_))),
        "the lost Home reply must be retryable, got {:?}",
        interrupted.err()
    );
    let interrupted = fixture.read().await;
    let old = interrupted.lifecycle.home.unwrap();
    assert!(old.receipt.is_none());
    assert_eq!(old.request.scope.as_ref(), Some(&routed.local.scope));
    assert_eq!(routed.local.prepare_calls.load(Ordering::SeqCst), 1);
    assert_eq!(routed.remote.prepare_calls.load(Ordering::SeqCst), 0);
    let original_disk = routed.local.inventory().await.unwrap().pop().unwrap();
    assert_eq!(original_disk.request, old.request);
    assert_local_generation_one(&database, &ctx.sandbox_id).await;

    let native_routing = MongoRuntimeRouting::open(&database, DEPLOYMENT, true)
        .await
        .unwrap();
    let reopened = worker(&fixture, &routed, native_routing, true);
    let receipt = fixture.execute(&reopened).await.unwrap();
    assert_eq!(
        store
            .commit_cold_create(ctx, &fixture.custody, receipt, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(())
    );

    let active = fixture.read().await;
    assert_eq!(active.status, SandboxStatus::Active);
    let home = active.lifecycle.home.unwrap();
    assert_eq!(home.request, old.request);
    assert_eq!(home.attachment().as_ref(), Some(&original_disk));
    assert_eq!(routed.local.prepare_calls.load(Ordering::SeqCst), 2);
    assert_eq!(routed.remote.prepare_calls.load(Ordering::SeqCst), 0);
    assert_local_generation_one(&database, &ctx.sandbox_id).await;
    database.drop().await.unwrap();
}

async fn assert_local_generation_one(database: &Database, id: &SandboxId) {
    let route = database
        .collection::<Document>("runtime_backend_routes")
        .find_one(doc! {"sandbox_id": id.as_str(), "deployment": DEPLOYMENT, "generation": 1_i64})
        .await
        .unwrap()
        .expect("generation one must have a durable provider route");
    assert_eq!(route.get_str("backend").unwrap(), "opensandbox");
}

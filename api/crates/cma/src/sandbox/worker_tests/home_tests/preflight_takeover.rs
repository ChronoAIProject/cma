use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use layer2_core::sandbox::{store::SandboxEventStore, SandboxEventKind};
use layer3_adapter::provider::PersistentHomeVolumes;
use mongodb::bson::{doc, Document};
use serde_json::{json, Value};

mod detached;
mod lost_dispatch;
mod rollback_inventory;
mod unresolved;

#[derive(Default)]
struct PvcApi {
    fail_template: AtomicBool,
    fail_pvc: AtomicBool,
    hold_post: AtomicBool,
    hold_reply: AtomicBool,
    reply_held: Notify,
    release_reply: Notify,
    arrived: Notify,
    release: Notify,
    sends: AtomicUsize,
    deletes: AtomicUsize,
    disk: Mutex<Option<Value>>,
}

fn error(code: StatusCode, reason: &str) -> (StatusCode, Json<Value>) {
    (
        code,
        Json(json!({"apiVersion":"v1","kind":"Status","status":"Failure",
        "reason":reason,"message":"fixture","code":code.as_u16()})),
    )
}

async fn template(State(api): State<Arc<PvcApi>>) -> (StatusCode, Json<Value>) {
    if api.fail_template.load(Ordering::SeqCst) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "InternalError");
    }
    (
        StatusCode::OK,
        Json(json!({
            "apiVersion":"snapshot.storage.k8s.io/v1","kind":"VolumeSnapshot",
            "metadata":{"name":"seed","uid":"seed-generation","annotations":{"cma/home-seed-format":"1"}},
            "status":{"readyToUse":true}
        })),
    )
}

async fn lookup(State(api): State<Arc<PvcApi>>) -> (StatusCode, Json<Value>) {
    if api.fail_pvc.load(Ordering::SeqCst) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "InternalError");
    }
    match api.disk.lock().unwrap().clone() {
        Some(claim) => (StatusCode::OK, Json(claim)),
        None => error(StatusCode::NOT_FOUND, "NotFound"),
    }
}

async fn inventory(State(api): State<Arc<PvcApi>>) -> Json<Value> {
    let items: Vec<_> = api.disk.lock().unwrap().clone().into_iter().collect();
    Json(json!({"apiVersion":"v1","kind":"PersistentVolumeClaimList","metadata":{},"items":items}))
}

async fn delete(
    State(api): State<Arc<PvcApi>>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(options): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut disk = api.disk.lock().unwrap();
    let Some(claim) = disk
        .as_ref()
        .filter(|claim| claim["metadata"]["name"] == name)
    else {
        return error(StatusCode::NOT_FOUND, "NotFound");
    };
    if options["preconditions"]["uid"] != claim["metadata"]["uid"]
        || options["preconditions"]["resourceVersion"] != claim["metadata"]["resourceVersion"]
    {
        return error(StatusCode::CONFLICT, "Conflict");
    }
    api.deletes.fetch_add(1, Ordering::SeqCst);
    (StatusCode::OK, Json(disk.take().unwrap()))
}

async fn allocate(
    State(api): State<Arc<PvcApi>>,
    Json(mut claim): Json<Value>,
) -> (StatusCode, Json<Value>) {
    api.sends.fetch_add(1, Ordering::SeqCst);
    if api.hold_post.swap(false, Ordering::SeqCst) {
        api.arrived.notify_one();
        api.release.notified().await;
    }
    {
        let mut disk = api.disk.lock().unwrap();
        if disk.is_some() {
            return error(StatusCode::CONFLICT, "AlreadyExists");
        }
        claim["metadata"]["uid"] = "original-pvc".into();
        claim["metadata"]["resourceVersion"] = "1".into();
        *disk = Some(claim.clone());
    }
    if api.hold_reply.swap(false, Ordering::SeqCst) {
        api.reply_held.notify_one();
        api.release_reply.notified().await;
    }
    (StatusCode::CREATED, Json(claim))
}

async fn with_provider(api: Arc<PvcApi>) -> (ColdHomeFixture, tokio::task::JoinHandle<()>) {
    provider_fixture(api, false).await
}

async fn provider_fixture(
    api: Arc<PvcApi>,
    journaled: bool,
) -> (ColdHomeFixture, tokio::task::JoinHandle<()>) {
    let mut fixture = ColdHomeFixture::with_dispatch(Vec::new(), journaled).await;
    let routes = Router::new()
        .route(
            "/apis/snapshot.storage.k8s.io/v1/namespaces/runtime/volumesnapshots/seed",
            get(template),
        )
        .route(
            "/api/v1/namespaces/runtime/persistentvolumeclaims/{name}",
            get(lookup).delete(delete),
        )
        .route(
            "/api/v1/namespaces/runtime/persistentvolumeclaims",
            get(inventory).post(allocate),
        )
        .with_state(api);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let client =
        layer3_adapter::kube_requests::client(kube::Config::new(endpoint.parse().unwrap()))
            .unwrap();
    let storage =
        PersistentHomeVolumes::namespaced(client, "runtime", "deployment", "local").unwrap();
    assert_eq!(storage.allocation_scope(), fixture.homes.allocation_scope());
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri =
        crate::sandbox::worker_tests::native_suspension_tests::runtime_image();
    fixture.adapter = Arc::new(
        CodexAdapter::with_backend(fixture.harness.backend.clone(), spec)
            .with_home_volumes(Arc::new(storage)),
    );
    (fixture, server)
}

async fn take_over(fixture: &ColdHomeFixture) -> OperationContext {
    let id = &fixture.claim.sandbox_id;
    let rows = fixture.database.collection::<Document>("sandboxes");
    let expired = fixture.store.outbox_debts().server_time_ms().await.unwrap() - 1;
    rows.update_one(
        doc! {"_id":id.as_str()},
        doc! {"$set":{"op_lease.lease_until_ms":expired}},
    )
    .await
    .unwrap();
    let previous = fixture
        .store
        .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(next) = fixture
        .store
        .sandbox_phases("provisioning")
        .claim_expired_operation(
            &previous,
            &format!("successor-{}", previous.owner_epoch + 1),
            previous.owner_epoch + 1,
        )
        .await
        .unwrap()
    else {
        panic!("expected takeover")
    };
    next
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_home_preflight_leaves_the_first_post_for_takeover() {
    for template_fails in [true, false] {
        let api = Arc::new(PvcApi::default());
        api.fail_template.store(template_fails, Ordering::SeqCst);
        api.fail_pvc.store(!template_fails, Ordering::SeqCst);
        let (fixture, server) = with_provider(api.clone()).await;
        assert!(matches!(
            fixture.create(&fixture.claim).await,
            Err(PhaseBError::RetryAfter(_))
        ));
        assert_eq!(api.sends.load(Ordering::SeqCst), 0);
        assert!(fixture.provider.mint_requests().is_empty());
        api.fail_template.store(false, Ordering::SeqCst);
        api.fail_pvc.store(false, Ordering::SeqCst);
        let next = take_over(&fixture).await;
        let result = fixture.create(&next).await;
        assert_eq!(
            api.sends.load(Ordering::SeqCst),
            1,
            "the successor must issue the first PVC POST"
        );
        let active = fixture.publish(&next, result.unwrap()).await;
        assert_eq!(fixture.provider.mint_requests().len(), 1);
        assert_eq!(
            active
                .lifecycle
                .home
                .unwrap()
                .receipt
                .unwrap()
                .storage_generation,
            "original-pvc"
        );
        server.abort();
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_home_dispatch_decodes_its_ack_before_refusing_it() {
    use crate::store::HomeDispatch;
    use layer2_core::sandbox::SandboxStoreError;

    let fixture = ColdHomeFixture::with_dispatch(Vec::new(), false).await;
    let parent = fixture.parent().await;
    let request = &parent.lifecycle.home.as_ref().unwrap().request;
    let attempt = || fixture.store.dispatch_cold_home(&fixture.claim, request);
    assert!(matches!(
        attempt().await.unwrap(),
        Some(HomeDispatch::First)
    ));

    let rows = fixture.database.collection::<Document>("sandboxes");
    let filter = doc! {"_id": fixture.claim.sandbox_id.as_str()};
    let row = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let mut legacy = row.get_document("op_create_home_dispatch").unwrap().clone();
    assert_eq!(
        legacy.remove("single_post"),
        Some(mongodb::bson::Bson::Boolean(true))
    );
    rows.update_one(
        filter.clone(),
        doc! {"$set": {"op_create_home_dispatch": &legacy}},
    )
    .await
    .unwrap();
    assert!(matches!(
        attempt().await.unwrap(),
        Some(HomeDispatch::Observe)
    ));

    rows.update_one(filter.clone(), doc! {"$set": {"op_create_home_ack": {}}})
        .await
        .unwrap();
    assert!(matches!(
        attempt().await,
        Err(SandboxStoreError::Corrupt(_))
    ));

    legacy.insert("foreign", 1_i64);
    rows.update_one(filter, doc! {"$set": {"op_create_home_dispatch": &legacy}})
        .await
        .unwrap();
    assert!(matches!(attempt().await, Err(SandboxStoreError::Conflict)));
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn outstanding_home_post_and_scoped_absence_never_grant_a_second_post() {
    for original_engine in [false, true] {
        assert_late_home_is_reused_after_takeover(original_engine).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_home_recheck_rejects_changed_home_before_setting_the_timer() {
    use crate::sandbox::worker::cold_home_recheck_deadline;

    let fixture = ColdHomeFixture::new(vec![]).await;
    let mut parent = fixture.parent().await;
    let timer = cold_home_recheck_deadline(&fixture.store, &fixture.claim, &parent)
        .await
        .unwrap()
        .unwrap();
    assert!(timer > tokio::time::Instant::now());
    parent.lifecycle.home = None;
    assert!(matches!(
        cold_home_recheck_deadline(&fixture.store, &fixture.claim, &parent).await,
        Err(PhaseBError::RetryAfter(_))
    ));
    let mut stale = fixture.claim.clone();
    stale.lease.op_fence += 1;
    assert!(matches!(
        cold_home_recheck_deadline(&fixture.store, &stale, &parent).await,
        Err(PhaseBError::CustodyLost)
    ));
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_engine_uncertain_mint_settles_rollback_without_bootstrap() {
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, RollbackCause, TimeoutPersistence as _,
    };

    let fixture = ColdHomeFixture::new(vec![]).await;
    fixture.harness.backend.record_credential_requests();
    fixture.provider.lose_next_mint_reply();
    assert!(matches!(
        fixture.create_with_engine(&fixture.claim, true).await,
        Err(PhaseBError::Fatal)
    ));
    assert_eq!(fixture.provider.mint_requests().len(), 1);
    assert!(fixture.harness.backend.bootstrap_requests().is_empty());
    assert_eq!(
        fixture
            .store
            .sandbox_phases("provisioning")
            .mark_fencing_rollback(&fixture.claim, Some(RollbackCause::EffectRefused))
            .await
            .unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused)
    );
    fixture.database.drop().await.unwrap();
}

async fn assert_late_home_is_reused_after_takeover(original_engine: bool) {
    let api = Arc::new(PvcApi::default());
    api.hold_post.store(true, Ordering::SeqCst);
    let (fixture, server) = with_provider(api.clone()).await;
    // A takeover with an unresolved credential dispatch independently fences the Create.
    fixture.accept_managed_key().await;
    let mut original = Box::pin(fixture.create_with_engine(&fixture.claim, original_engine));
    tokio::select! {
        _ = api.arrived.notified() => (),
        result = &mut original => panic!("expected blocked PVC POST: {:?}",result.err()),
    }
    let next = take_over(&fixture).await;
    assert_eq!(next.lease.op_id, fixture.claim.lease.op_id);
    assert_eq!(
        next.lease.originating_fence(),
        fixture.claim.lease.originating_fence()
    );
    assert_eq!(
        next.lease.deadline_at_ms,
        fixture.claim.lease.deadline_at_ms
    );
    assert!(next.lease.op_fence > fixture.claim.lease.op_fence);
    assert!(matches!(
        fixture.create_with_engine(&next, !original_engine).await,
        Err(PhaseBError::RetryAfter(_))
    ));
    assert_eq!(api.sends.load(Ordering::SeqCst), 1);
    api.release.notify_one();
    assert!(original.await.is_err());
    let result = fixture
        .create_with_engine(&next, !original_engine)
        .await
        .unwrap();
    let active = fixture.publish(&next, result).await;
    let events = fixture
        .store
        .sandbox_events(&next.sandbox_id, 0, 50)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                &event.kind,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Active
                }
            ))
            .count(),
        1,
    );
    assert_eq!(
        active
            .lifecycle
            .home
            .unwrap()
            .receipt
            .unwrap()
            .storage_generation,
        "original-pvc"
    );
    assert_eq!(api.sends.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.provider.mint_requests().len(), 1);
    server.abort();
    fixture.database.drop().await.unwrap();
}

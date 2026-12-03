use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::SandboxStore;
use mongodb::bson::{doc, Document};

async fn active_native() -> (FencedNativeFixture, Sandbox) {
    let fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    (fixture, active)
}

async fn observe_loss(fixture: &FencedNativeFixture, active: &Sandbox) -> Sandbox {
    let now = after_durable_boundary(active).await;
    SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(&runtime_image()),
        Arc::new(fixture.policy()),
        "test".into(),
    )
    .initialize(now)
    .await
    .unwrap();
    let recovering = fixture.stored(&active.id).await;
    assert_eq!(recovering.status, SandboxStatus::Reviving);
    assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        recovering.retained_runtime_binding(),
        active.runtime.as_ref()
    );
    assert!(recovering.runtime.is_none());
    recovering
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stale_loss_observation_and_worker_cannot_suspend_a_newer_recovery() {
    let (fixture, active) = active_native().await;
    fixture.backend().restart_process().await;
    let observed_at = rfc3339_at(after_durable_boundary(&active).await);
    let stale_observation = SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_runtime: active.runtime.clone(),
        native_retirement_finality: false,
        retain_runtime: true,
        interruption_cause: Default::default(),
        observed_at,
    };
    let recovering = observe_loss(&fixture, &active).await;
    let store = &fixture.store;
    let phases = store.sandbox_phases("reviving");
    let rows = fixture.database().collection::<Document>("sandboxes");
    let identity = doc! { "_id": active.id.as_str() };
    let original = recovering.in_flight_operation().unwrap();
    let expiry = phases.server_time_ms().await.unwrap() - 1;
    let expired = rows
        .update_one(
            doc! {
                "_id": active.id.as_str(),
                "op_lease.op_id": &original.op_id,
                "op_lease.op_fence": i64::try_from(original.op_fence).unwrap(),
            },
            doc! { "$set": { "op_lease.lease_until_ms": expiry } },
        )
        .await
        .unwrap();
    assert_eq!(expired.modified_count, 1);
    let stale = fixture.context(&active.id).await;
    assert_eq!(stale.lease.op_id, original.op_id);
    assert_eq!(stale.lease.op_fence, original.op_fence);
    assert_eq!(stale.lease.lease_until_ms, expiry);
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&stale, "fixture-recovery-successor", stale.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the successor must claim the expired recovery");
    };
    assert_eq!(successor.lease.op_id, stale.lease.op_id);
    assert_eq!(successor.lease.op_fence, stale.lease.op_fence + 1);
    let current = rows.find_one(identity.clone()).await.unwrap().unwrap();
    let request = fixture.backend().request().await;
    let calls = fixture.backend().calls.snapshot();
    assert_eq!(
        store.recover_runtime_loss(stale_observation).await.unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(
        phases
            .renew_operation_lease(&stale, phases.server_time_ms().await.unwrap())
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    let worker = fixture.worker_for(&runtime_image(), &stale.lease.owner_member);
    assert!(worker
        .prove_stopped_without_revive_launch(store, &stale)
        .await
        .unwrap()
        .is_none());
    assert_eq!(rows.find_one(identity).await.unwrap(), Some(current));
    assert_eq!(fixture.backend().request().await, request);
    assert_eq!(fixture.backend().calls.snapshot(), calls);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_original_home_or_provider_object_never_creates_an_empty_replacement() {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::agent_manager::takeover::SandboxOperationAuthority;
    use crate::sandbox::worker::{fenced_timeout::OperationContext, SandboxReceiverCustody};
    use layer2_core::agent_ownership::WorkScope;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct MissingReceiver(Arc<AtomicUsize>);

    #[async_trait::async_trait]
    impl SandboxReceiverCustody for MissingReceiver {
        async fn confirm_operation(
            &self,
            _: &WorkScope<'_>,
            _: &OperationContext,
        ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        }
    }

    for missing in [api::VOLUME, api::MEMBER] {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let store = Arc::new(store);
        let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
        let native = fixture::NativeFixture::new(&mut active).await;
        store.create_sandbox(active.clone()).await.unwrap();
        {
            let mut state = native.api.state.lock().unwrap();
            assert!(state.rows.remove(api::POD).is_some());
            state.rows.get_mut(api::MEMBER).unwrap()["spec"]["operatingMode"] =
                serde_json::json!("Suspended");
        }
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        SandboxReconciler::new(
            store.clone(),
            native.adapter.clone(),
            Arc::new(harness.policy),
            "test".into(),
        )
        .initialize(after_durable_boundary(&active).await)
        .await
        .unwrap();
        let recovering = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(recovering.status, SandboxStatus::Reviving);
        assert!(recovering.runtime.is_none());
        assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
        assert_eq!(
            recovering.retained_runtime_binding(),
            active.runtime.as_ref()
        );
        let original = recovering.in_flight_operation().unwrap();
        let first_call = {
            let mut state = native.api.state.lock().unwrap();
            assert!(state.rows.remove(missing).is_some());
            let remaining = if missing == api::VOLUME {
                api::MEMBER
            } else {
                api::VOLUME
            };
            assert!(state.rows.contains_key(remaining));
            state.calls.len()
        };

        let phases = store.sandbox_phases("reviving");
        let rows = database.collection::<Document>("sandboxes");
        let expired = rows
            .update_one(
                doc! { "_id": active.id.as_str(), "op_lease.op_id": &original.op_id },
                doc! { "$set": { "op_lease.lease_until_ms": phases.server_time_ms().await.unwrap() - 1 } },
            )
            .await
            .unwrap();
        assert_eq!(expired.modified_count, 1);
        let (worker, effects) =
            reopen_worker(&database, &store, "fixture-member", native.adapter.clone()).await;
        let refused = MissingReceiver::default();
        let attempts = refused.0.clone();
        let before_dispatch = native.api.state.lock().unwrap().calls.len();
        worker
            .install_scoped_operations(store.clone(), refused, effects)
            .unwrap();
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
                .await
                .unwrap(),
            0,
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        {
            let state = native.api.state.lock().unwrap();
            let proof_reads = &state.calls[before_dispatch..];
            assert!(
                proof_reads.iter().any(|(method, resource)| method == "GET" && resource == missing),
                "the worker must inspect missing {missing} before it falls back to receiver custody: {proof_reads:?}",
            );
            assert!(proof_reads.iter().all(|(method, _)| method == "GET"));
        }
        let stopped = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(stopped.status, SandboxStatus::Reviving);
        assert_eq!(stopped.lifecycle.home, active.lifecycle.home);
        assert_eq!(stopped.retained_runtime_binding(), active.runtime.as_ref());
        assert_eq!(stopped.in_flight_operation().unwrap().op_id, original.op_id);
        assert!(!stopped.lifecycle.home.unwrap().released);
        {
            let state = native.api.state.lock().unwrap();
            assert!(state.calls.len() > first_call);
            assert!(state.calls[first_call..]
                .iter()
                .all(|(method, _)| method == "GET"));
        }
        database.drop().await.unwrap();
    }
}

async fn reopen_worker(
    database: &mongodb::Database,
    store: &Arc<crate::store::MongoSandboxStore>,
    member: &str,
    adapter: Arc<dyn SandboxAdapter>,
) -> (
    Arc<SandboxWorker>,
    crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects,
) {
    use crate::sandbox::{
        funding::NoopFundingAdapter, native_image_update::NativeImageUpdate,
        scoped_sandbox_effects::RetainedSandboxEffects, worker::SandboxWorkerConfig,
    };
    use crate::store::MongoSandboxStore;

    let custody = Arc::new(
        MongoSandboxStore::retained_revive_fixture_custody(database.client(), database.name())
            .await,
    );
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let worker = SandboxWorker::new(
        harness.worker_dependencies(store.clone(), adapter.clone(), harness.credentials.clone()),
        SandboxWorkerConfig::new(member, "test", runtime_image(), harness.policy),
    );
    let effects = RetainedSandboxEffects {
        worker: Arc::downgrade(&worker),
        store: store.clone(),
        managed_credentials: None,
        credential_store: custody.clone(),
        image_update: NativeImageUpdate::new(
            store.clone(),
            adapter,
            Arc::new(NoopFundingAdapter),
            harness.credentials,
            custody,
            "test".into(),
        ),
    };
    (worker, effects)
}

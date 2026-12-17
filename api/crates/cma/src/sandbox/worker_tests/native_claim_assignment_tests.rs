use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, FencedTimeoutGuard, OperationContext, Outcome, PhaseBError, QuiescenceProof,
};
use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use mongodb::bson::doc;
use tokio::time::Instant;

#[path = "native_create_retry_tests.rs"]
mod native_create_retry_tests;

fn call_count(pools: &Pools, operation: &str) -> usize {
    pools
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| **call == operation)
        .count()
}

// The scoped scheduler requires MongoDB. For the memory-store races drive the
// same Home transitions, persisting the selection and Claim before observing.
pub(super) async fn pending_assignment(
    h: &Harness,
    created: &Sandbox,
    pools: Arc<Pools>,
) -> (CodexAdapter, Sandbox) {
    let (adapter, mut parent) = reserved_assignment(h, created, pools).await;
    save_assignment_claim(&h.store, &adapter, &mut parent)
        .await
        .unwrap();
    (adapter, parent)
}

pub(super) async fn reserved_assignment(
    h: &Harness,
    created: &Sandbox,
    pools: Arc<Pools>,
) -> (CodexAdapter, Sandbox) {
    use crate::sandbox::home_native;
    use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy, RuntimeProvisionRequest, SandboxSpec};

    pools.pending_claim.store(true, Ordering::SeqCst);
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = NATIVE_POOL_FIXTURE_IMAGE.into();
    let adapter = CodexAdapter::with_backend(
        Backend {
            pools: pools.clone(),
            backend: h.backend.clone(),
        },
        spec,
    )
    .with_home_volumes(pools);
    let now = start_time(created);
    let mut parent = h
        .store
        .claim_sandbox_work(
            &created.id,
            "native-test",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();
    let request = RuntimeProvisionRequest {
        funded_until: None,
        native_canary_image: None,
        native_allocation_key: None,
        released: None,
        generation: 1,
        spec: SandboxSpec {
            sandbox_id: parent.id.to_string(),
            created_by: Some("test".into()),
            ..Default::default()
        },
    };
    let home = SandboxHome::reserve(
        &parent.id,
        HomeVolumePolicy {
            mode: HomeVolumeMode::NativeVctFullHomeV2,
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: String::new(),
            template_generation: String::new(),
        },
    )
    .unwrap();
    let selection = home_native::reserve(&adapter, &request, home)
        .await
        .unwrap();
    parent.lifecycle.home = Some(Box::new(selection));
    parent.revision += 1;
    h.store
        .save_sandbox(parent.revision - 1, parent.clone())
        .await
        .unwrap();
    (adapter, parent)
}

pub(super) async fn save_assignment_claim(
    store: &InMemorySandboxStore,
    adapter: &CodexAdapter,
    parent: &mut Sandbox,
) -> Result<(), SandboxStoreError> {
    use crate::sandbox::home_native;

    let claim = home_native::COLD_CREATE_ALLOCATION
        .scope(
            (),
            home_native::next(adapter, parent.lifecycle.home.as_deref().unwrap()),
        )
        .await
        .unwrap()
        .unwrap();
    parent.lifecycle.home = Some(Box::new(claim));
    parent.revision += 1;
    store
        .save_sandbox(parent.revision - 1, parent.clone())
        .await
}

pub(super) fn mongo_native_worker(
    fixture: &ColdFixture,
    pools: Arc<Pools>,
    member: &str,
    fast_retry: bool,
) -> Arc<SandboxWorker> {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = NATIVE_POOL_FIXTURE_IMAGE.into();
    let adapter = Arc::new(
        CodexAdapter::with_backend(
            Backend {
                pools: pools.clone(),
                backend: fixture.harness.backend.clone(),
            },
            spec,
        )
        .with_home_volumes(pools),
    );
    let policy = layer3_adapter::HomeVolumePolicy {
        mode: layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "storage".into(),
        capacity_gib: 64,
        template_name: String::new(),
        template_generation: String::new(),
    };
    SandboxWorker::new(
        fixture.harness.worker_dependencies(
            Arc::new(fixture.mongo.store.clone()),
            adapter,
            fixture.harness.credentials.clone(),
        ),
        SandboxWorkerConfig::new(
            member,
            "test",
            NATIVE_POOL_FIXTURE_IMAGE,
            fixture.harness.policy.clone(),
        )
        .with_home_policy(Some(policy))
        .with_native_create_retry(fast_retry),
    )
}

pub(super) async fn schedule_pending_create(
    fixture: &ColdFixture,
    worker: &SandboxWorker,
    ctx: &OperationContext,
) -> i64 {
    let store = &fixture.mongo.store;
    let phases = store.sandbox_phases("provisioning");
    let start = phases.server_time_ms().await.unwrap();
    let elapsed = Instant::now();
    let clock = || start + i64::try_from(elapsed.elapsed().as_millis()).unwrap();
    assert_eq!(
        FencedTimeoutGuard::new(&phases, &clock)
            .run::<_, QuiescenceProof>(
                ctx,
                fixture.execute_b2(worker, store, ctx),
                async |_| panic!("the pending observation must not exhaust Create"),
                async |_| panic!("a pending Claim cannot publish Create"),
                async |_, _| panic!("a pending Claim cannot roll back Create"),
            )
            .await
            .unwrap(),
        Outcome::RetryScheduled,
    );
    start
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn pending_assignment_provisions_in_one_attempt_without_another_allocation() {
    let fixture = ColdFixture::open(vec![], None).await;
    let ctx = &fixture.context;
    let pools = pools_with_store(Arc::new(fixture.mongo.store.clone()), &[]);
    pools.pending_claim.store(true, Ordering::SeqCst);
    let worker = mongo_native_worker(&fixture, pools.clone(), &ctx.lease.owner_member, false);
    let started = Instant::now();
    let assign = async {
        pools.observed.notified().await;
        tokio::time::sleep(Duration::from_millis(750)).await;
        pools.pending_claim.store(false, Ordering::SeqCst);
    };
    let (result, ()) = tokio::join!(
        fixture.execute_b2(&worker, &fixture.mongo.store, ctx),
        assign
    );
    result.unwrap();
    let provisioned = fixture.read().await;
    assert_eq!(provisioned.status, SandboxStatus::Provisioning);
    let operation = provisioned.operation_lease().unwrap();
    assert_eq!(operation.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(operation.phase, OpExecPhase::Executing);
    assert_eq!(operation.op_id, ctx.lease.op_id);
    assert_eq!(operation.originating_fence(), ctx.lease.originating_fence());
    let binding = provisioned.runtime.as_ref().unwrap();
    assert_eq!(binding.provision_generation, Some(1));
    assert!(binding.boot_id.is_some());
    assert_eq!(provisioned.credential.key_generation, 0);
    assert!(!provisioned.credential.delivered);
    assert_eq!(provisioned.work.attempts, 0);
    assert_eq!(
        fixture
            .mongo
            .store
            .read_admitted_sandbox_operation(
                &ctx.sandbox_id,
                layer2_core::sandbox_shard_id(ctx.resource_id()),
            )
            .await
            .unwrap()
            .unwrap()
            .attempt,
        0
    );
    let home = provisioned.lifecycle.home.unwrap();
    let claim = home.native_pool.as_ref().unwrap().claim.as_ref().unwrap();
    assert_eq!(claim.uid, "claim-uid");
    assert_eq!(claim.sandbox_name.as_deref(), Some("warm-member"));
    assert!(home.receipt.is_some());
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(call_count(&pools, "select"), 1);
    assert_eq!(call_count(&pools, "claim"), 1);
    assert!(call_count(&pools, "observe") > 1);
    assert_eq!(call_count(&pools, "adopt"), 1);
    fixture.mongo.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sustained_pending_assignment_is_bounded_and_retries_the_persisted_claim() {
    let fixture = ColdFixture::open(vec![], None).await;
    let store = &fixture.mongo.store;
    let ctx = &fixture.context;
    let phases = store.sandbox_phases("provisioning");
    let pools = pools_with_store(Arc::new(store.clone()), &[]);
    pools.pending_claim.store(true, Ordering::SeqCst);
    let worker = mongo_native_worker(&fixture, pools.clone(), &ctx.lease.owner_member, false);
    let started = Instant::now();
    schedule_pending_create(&fixture, &worker, ctx).await;
    assert!((Duration::from_secs(5)..Duration::from_secs(6)).contains(&started.elapsed()));
    let pending = fixture.read().await;
    assert_eq!(pending.status, SandboxStatus::Provisioning);
    assert!(pending.runtime.is_none());
    let operation = pending.operation_lease().unwrap();
    assert_eq!(operation.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(operation.phase, OpExecPhase::Executing);
    assert_eq!(operation.op_id, ctx.lease.op_id);
    assert_eq!(operation.originating_fence(), ctx.lease.originating_fence());
    let home = pending.lifecycle.home.as_ref().unwrap();
    let original = home.native_pool.as_ref().unwrap().claim.clone().unwrap();
    assert!(original.sandbox_name.is_none());
    assert!(home.receipt.is_none());
    assert_eq!(call_count(&pools, "claim"), 1);
    assert_eq!(call_count(&pools, "adopt"), 0);
    let observed = call_count(&pools, "observe");
    let row = fixture
        .mongo
        .rows
        .find_one(doc! {"_id": ctx.resource_id()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("op_attempt").unwrap(), 1);
    let ready_at = row.get_i64("op_retry_at_ms").unwrap();
    let pending_ctx = fixture.read_scheduled_context().await;
    let wait = pending_ctx.lease.lease_until_ms - phases.server_time_ms().await.unwrap();
    if wait > 0 {
        tokio::time::sleep(Duration::from_millis(u64::try_from(wait + 1).unwrap())).await;
    }
    assert_eq!(call_count(&pools, "observe"), observed);
    assert_eq!(
        phases
            .claim_expired_operation(&pending_ctx, "replacement", pending_ctx.owner_epoch + 1)
            .await
            .unwrap(),
        Confirmed::Superseded
    );

    pools.pending_claim.store(false, Ordering::SeqCst);
    let wait = ready_at - phases.server_time_ms().await.unwrap();
    if wait > 0 {
        tokio::time::sleep(Duration::from_millis(u64::try_from(wait + 1).unwrap())).await;
    }
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&pending_ctx, "replacement", pending_ctx.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the due original Claim must acquire a successor");
    };
    assert_eq!(successor.lease.op_fence, pending_ctx.lease.op_fence + 1);
    assert_eq!(successor.lease.op_id, ctx.lease.op_id);
    let replacement = mongo_native_worker(&fixture, pools.clone(), "replacement", false);
    fixture
        .execute_b2(&replacement, store, &successor)
        .await
        .unwrap();
    let recovered = fixture.read().await;
    assert!(recovered.runtime.is_some());
    let assigned = pools.claim.lock().unwrap().clone().unwrap();
    assert_eq!(assigned.uid, original.uid);
    assert_eq!(assigned.request, original.request);
    assert_eq!(call_count(&pools, "select"), 1);
    assert_eq!(call_count(&pools, "claim"), 1);
    assert_eq!(call_count(&pools, "adopt"), 1);
    fixture.mongo.drop_database().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn assignment_dependency_and_identity_errors_return_without_polling_or_adoption() {
    for error in [
        AdapterError::Unavailable("fixture transport failure".into()),
        AdapterError::Rejected("native claim UID changed".into()),
    ] {
        let fixture = ColdFixture::open(vec![], None).await;
        let ctx = &fixture.context;
        let store = &fixture.mongo.store;
        let pools = pools_with_store(Arc::new(store.clone()), &["observe"]);
        let worker = mongo_native_worker(&fixture, pools.clone(), &ctx.lease.owner_member, false);
        assert!(matches!(
            fixture.execute_b2(&worker, store, ctx).await,
            Err(PhaseBError::RetryNativeHomeAt { class: None, .. })
        ));
        let persisted = fixture.read().await.lifecycle.home.unwrap();
        let expected = error.to_string();
        *pools.observe_error.lock().unwrap() = Some(error);
        let adapter = CodexAdapter::with_backend(
            Backend {
                pools: pools.clone(),
                backend: fixture.harness.backend.clone(),
            },
            CodexSandboxSpec::default(),
        )
        .with_home_volumes(pools.clone());
        let started = Instant::now();
        let error = crate::sandbox::home_native::next(&adapter, &persisted)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), expected);
        assert!(started.elapsed() < Duration::from_millis(250));
        assert_eq!(call_count(&pools, "observe"), 2);
        assert_eq!(call_count(&pools, "claim"), 1);
        assert_eq!(call_count(&pools, "adopt"), 0);
        assert_eq!(fixture.read().await.lifecycle.home, Some(persisted));
        fixture.mongo.drop_database().await;
    }
}

#[tokio::test(start_paused = true)]
async fn cancelling_assignment_wait_retains_original_claim_without_detached_work() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let pools = pools(&harness, &[]);
    let (adapter, parent) = pending_assignment(&harness, &created, pools.clone()).await;
    let task = tokio::spawn(async move {
        crate::sandbox::home_native::next(&adapter, parent.lifecycle.home.as_deref().unwrap()).await
    });
    tokio::time::timeout(Duration::from_secs(1), pools.observed.notified())
        .await
        .expect("the persisted Claim must reach observation");
    assert!(!task.is_finished());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let original = harness.stored(&created.id).await.lifecycle.home.unwrap();
    let claim = original
        .native_pool
        .as_ref()
        .unwrap()
        .claim
        .clone()
        .unwrap();
    assert_eq!(claim.uid, "claim-uid");
    assert!(claim.sandbox_name.is_none());
    assert!(original.receipt.is_none());
    let observed = call_count(&pools, "observe");
    pools.pending_claim.store(false, Ordering::SeqCst);
    tokio::time::advance(Duration::from_secs(10)).await;
    assert_eq!(call_count(&pools, "observe"), observed);
    assert_eq!(
        harness.stored(&created.id).await.lifecycle.home,
        Some(original)
    );
    assert_eq!(pools.claim.lock().unwrap().as_ref(), Some(&claim));
    assert_eq!(call_count(&pools, "claim"), 1);
    assert_eq!(call_count(&pools, "adopt"), 0);
}

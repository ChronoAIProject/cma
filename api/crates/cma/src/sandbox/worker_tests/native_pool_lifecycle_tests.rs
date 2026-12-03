use super::*;

use crate::sandbox::worker::fenced_timeout::{OperationContext, PhaseBError};
use crate::sandbox::worker_tests::{
    execution_tests::k1_cold::ColdFixture,
    native_suspension_tests::runtime_image as fenced_runtime_image,
};
use crate::store::MongoSandboxStore;

#[path = "native_pool_lifecycle_tests/retirement.rs"]
mod retirement;

#[tokio::test]
async fn native_claim_restart_replays_every_persisted_stage_and_pins_default_image() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let pools = pools(&harness, &["claim", "observe", "adopt"]);
    let now = start_time(&created);
    for step in 0..12 {
        worker(&harness, pools.clone())
            .run_one(&created.id, now + Duration::from_secs(step * 31))
            .await
            .unwrap();
        let record = harness.stored(&created.id).await;
        if record.status == SandboxStatus::Active {
            break;
        }
    }
    let active = harness.stored(&created.id).await;
    assert_eq!(active.status, SandboxStatus::Active);
    let home = active.lifecycle.home.as_ref().unwrap();
    assert!(home.request.scope.is_some());
    assert_eq!(home.request.policy.template_name, "remote-seed");
    assert_eq!(home.request.policy.template_generation, "remote-seed-uid");
    assert_eq!(
        home.native_pool.as_ref().unwrap().request.home,
        home.request
    );
    assert_eq!(home.receipt.as_ref().unwrap().storage_generation, "pvc-uid");
    assert_eq!(
        active.runtime.as_ref().unwrap().runtime_version,
        home.native_pool
            .as_ref()
            .unwrap()
            .request
            .pool
            .spec
            .image
            .uri
    );
    assert_eq!(
        pools
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|v| **v == "select")
            .count(),
        1
    );
    assert!(pools.failures.lock().unwrap().is_empty());
}

fn fenced_native_pool_worker(
    fixture: &ColdFixture,
    store: &Arc<MongoSandboxStore>,
    pools: &Arc<Pools>,
    context: &OperationContext,
    image: &str,
    home_policy: layer3_adapter::HomeVolumePolicy,
) -> Arc<SandboxWorker> {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = image.into();
    spec.deployment.image.labels.extend([
        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
        ("dev.chrono.cma.home-layout".into(), "2".into()),
    ]);
    let adapter = Arc::new(
        CodexAdapter::with_backend(
            Backend {
                pools: pools.clone(),
                backend: fixture.harness.backend.clone(),
            },
            spec,
        )
        .with_home_volumes(pools.clone()),
    );
    SandboxWorker::new(
        fixture.harness.worker_dependencies(
            store.clone(),
            adapter,
            fixture.harness.credentials.clone(),
        ),
        SandboxWorkerConfig::new(
            &context.lease.owner_member,
            "test",
            image,
            fixture.harness.policy.clone(),
        )
        .with_home_policy(Some(home_policy))
        .with_native_create_retry(true),
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_retirement_recovers_unpublished_claim_and_disk_then_cleans_before_home_release() {
    for interruption in ["claim", "observe", "adopt"] {
        retirement::exercise(interruption).await;
    }
}

#[tokio::test]
async fn claim_created_after_deletion_loses_database_cas_and_is_reconciled_without_credentials() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let pools = pools(&harness, &[]);
    pools.delay_claim.store(true, Ordering::SeqCst);
    let now = start_time(&created);
    let slow = worker(&harness, pools.clone());
    let id = created.id.clone();
    let job = tokio::spawn(async move { slow.run_one(&id, now).await });
    tokio::time::timeout(Duration::from_secs(2), pools.entered.notified())
        .await
        .unwrap();
    harness
        .service
        .delete(
            &caller("owner", [Capability::DeleteOwnSandbox]),
            &created.id,
        )
        .await
        .unwrap();
    for step in 1..6 {
        worker(&harness, pools.clone())
            .run_one(&created.id, now + Duration::from_secs(step))
            .await
            .unwrap();
    }
    assert_eq!(
        harness.stored(&created.id).await.status,
        SandboxStatus::Retired
    );
    pools.resume.notify_one();
    assert!(matches!(
        job.await.unwrap(),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(pools.claim.lock().unwrap().is_some());
    let backend = Backend {
        pools: pools.clone(),
        backend: harness.backend.clone(),
    };
    let adapter = Arc::new(
        CodexAdapter::with_backend(backend, CodexSandboxSpec::default())
            .with_home_volumes(pools.clone()),
    );
    crate::sandbox::reconciliation::SandboxReconciler::new(
        harness.store.clone(),
        adapter,
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
    .initialize(now + Duration::from_secs(31))
    .await
    .unwrap();
    assert!(pools.claim.lock().unwrap().is_none());
    assert!(pools.calls.lock().unwrap().contains(&"reclaim"));
    assert!(!harness
        .actions
        .snapshot()
        .iter()
        .any(|v| v.starts_with("mint:")));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_provisioning_takeover_preserves_claim_and_reaches_active() {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;

    let fixture = Arc::new(ColdFixture::open(Vec::new(), None).await);
    let original_context = fixture.context.clone();
    let first = pools_with_store(Arc::new(fixture.mongo.store.clone()), &["status"]);
    let mut policy = home_tests::home_policy();
    policy.mode = layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2;
    policy.template_name.clear();
    policy.template_generation.clear();
    let build_worker = |fixture: &ColdFixture| {
        let image = crate::sandbox::worker_tests::native_suspension_tests::runtime_image();
        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri.clone_from(&image);
        let adapter = Arc::new(
            CodexAdapter::with_backend(
                Backend {
                    pools: first.clone(),
                    backend: fixture.harness.backend.clone(),
                },
                spec,
            )
            .with_home_volumes(first.clone()),
        );
        SandboxWorker::new(
            fixture.harness.worker_dependencies(
                Arc::new(fixture.mongo.store.clone()),
                adapter,
                fixture.harness.credentials.clone(),
            ),
            SandboxWorkerConfig::new(
                &fixture.context.lease.owner_member,
                "test",
                image,
                fixture.harness.policy.clone(),
            )
            .with_home_policy(Some(policy.clone())),
        )
    };
    let worker = build_worker(&fixture);
    let mut task = tokio::spawn({
        let fixture = fixture.clone();
        async move { fixture.execute(&worker).await.map(|_| ()) }
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            _ = first.entered.notified() => {},
            result = &mut task => panic!("Create exited before runtime status: {result:?}"),
        }
    })
    .await
    .expect("provider did not reach runtime status");
    let original = fixture.read().await;
    assert!(original.runtime.is_none());
    let home = original.lifecycle.home.as_ref().unwrap();
    assert!(home.receipt.as_ref().unwrap().native_authority.is_some());
    let runtimes = fixture.harness.backend.inventory().await.unwrap();
    assert_eq!(runtimes.len(), 1);
    assert_eq!(original.operation_lease(), Some(&original_context.lease));
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    let mut fixture = Arc::try_unwrap(fixture).ok().unwrap();
    let phases = fixture.mongo.store.sandbox_phases("provisioning");
    let now = phases.server_time_ms().await.unwrap();
    let delay = original_context
        .lease
        .lease_until_ms
        .saturating_sub(now)
        .max(0);
    tokio::time::sleep(Duration::from_millis(u64::try_from(delay).unwrap() + 5)).await;
    let previous = fixture
        .mongo
        .store
        .read_admitted_sandbox_operation(
            &original_context.sandbox_id,
            layer2_core::sandbox_shard_id(original_context.resource_id()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(previous.lease, original_context.lease);
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&previous, "successor", previous.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("expired native Create was not transferred");
    };
    assert_eq!(successor.lease.op_id, original_context.lease.op_id);
    assert_eq!(
        successor.lease.originating_fence(),
        original_context.lease.originating_fence()
    );
    assert!(successor.lease.op_fence > original_context.lease.op_fence);
    fixture.context = fixture.stage_execution_lease(&successor).await;
    let worker = build_worker(&fixture);
    let receipt = fixture.execute(&worker).await.unwrap();
    let recovered = fixture.read().await;
    assert_eq!(recovered.lifecycle.home.as_ref(), Some(home));
    assert_eq!(
        recovered.runtime.as_ref().unwrap().runtime_id,
        runtimes[0].handle.as_str()
    );
    assert_eq!(recovered.operation_lease(), Some(&fixture.context.lease));
    assert_eq!(
        phases
            .renew_operation_lease(&original_context, phases.server_time_ms().await.unwrap())
            .await
            .unwrap(),
        Confirmed::StaleFence,
        "replaced claim must lose renewal authority",
    );
    assert_eq!(fixture.read().await, recovered);
    assert_eq!(fixture.harness.backend.inventory().await.unwrap(), runtimes);
    assert_eq!(
        fixture
            .mongo
            .store
            .commit_cold_create(
                &fixture.context,
                &fixture.custody,
                receipt,
                &layer2_core::now_rfc3339()
            )
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let active = fixture.read().await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.lifecycle.home, recovered.lifecycle.home);
    assert_eq!(active.runtime, recovered.runtime);
    assert_eq!(fixture.harness.backend.inventory().await.unwrap(), runtimes);
    fixture.mongo.drop_database().await;
}

pub(super) async fn hold_runtime_status(pools: &Pools) {
    let hold = {
        let mut failures = pools.failures.lock().unwrap();
        failures.front() == Some(&"status") && failures.pop_front().is_some()
    };
    if hold {
        pools.entered.notify_one();
        pools.resume.notified().await;
    }
}

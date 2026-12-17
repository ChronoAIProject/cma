use super::*;

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::sandbox::worker_tests::{
    execution_tests::k1_cold::ColdFixture,
    native_suspension_tests::runtime_image as fenced_runtime_image,
};
use crate::store::MongoSandboxStore;
use mongodb::bson::doc;

#[path = "native_pool_lifecycle_tests/retirement.rs"]
mod retirement;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_claim_restart_replays_every_persisted_stage_and_pins_default_image() {
    let mut fixture = ColdFixture::open(vec![], None).await;
    let original = fixture.context.clone();
    let mut pools = pools_with_store(
        Arc::new(fixture.mongo.store.clone()),
        &["claim", "observe", "adopt"],
    );
    Arc::get_mut(&mut pools).unwrap().released_selections = Some(Mutex::new(vec![]));
    let admitted_image = fenced_runtime_image();
    let changed_default = format!("registry.example/runtime@sha256:{}", "f".repeat(64));
    assert_ne!(admitted_image, changed_default);
    let mut policy = home_tests::home_policy();
    policy.mode = layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2;
    policy.template_name.clear();
    policy.template_generation.clear();
    let mut context = original.clone();
    let mut store = Arc::new(fixture.mongo.store.clone());
    let mut image = admitted_image.as_str();
    let mut request = None;
    let mut home_digest = None;
    let mut first_claim: Option<NativePoolClaim> = None;
    let mut assigned_claim = None;
    let mut adopted_disk = None;

    for stage in ["claim", "observe", "adopt"] {
        let worker =
            fenced_native_pool_worker(&fixture, &store, &pools, &context, image, policy.clone());
        fixture.context = context.clone();
        let outcome = fixture.execute(&worker).await;
        let error = outcome
            .err()
            .expect("lost native response must prevent completion");
        match stage {
            "claim" => assert!(
                matches!(error, PhaseBError::RetryAfter(_)),
                "{stage}: {error:?}"
            ),
            _ => assert!(
                matches!(error, PhaseBError::RetryNativeHomeAt { .. }),
                "{stage}: {error:?}"
            ),
        }
        assert_eq!(pools.calls.lock().unwrap().last().copied(), Some(stage));

        let pending = store
            .get_sandbox(&original.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pending.status, SandboxStatus::Provisioning);
        assert!(pending.runtime.is_none(), "{stage}");
        let home = pending.lifecycle.home.unwrap();
        assert!(home.receipt.is_none(), "{stage}");
        assert!(home.request.scope.is_some());
        assert_eq!(
            home.request.policy.mode,
            layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2
        );
        assert!(home.request.policy.template_name.is_empty());
        assert!(home.request.policy.template_generation.is_empty());
        let digest = home.request.computed_sha256();
        if let Some(original_digest) = &home_digest {
            assert_eq!(&digest, original_digest, "{stage}");
        } else {
            home_digest = Some(digest);
        }
        let native = home.native_pool.as_ref().unwrap();
        assert_eq!(native.request.home, home.request, "{stage}");
        if let Some(original_request) = &request {
            assert_eq!(&native.request, original_request, "{stage}");
        } else {
            request = Some(native.request.clone());
        }
        let physical_claim = pools.claim.lock().unwrap().clone().unwrap();
        assert_eq!(physical_claim.request, native.request);
        if let Some(first) = &first_claim {
            assert_eq!(physical_claim.uid, first.uid, "{stage}");
            assert_eq!(physical_claim.name, first.name, "{stage}");
            assert_eq!(physical_claim.request, first.request, "{stage}");
        } else {
            first_claim = Some(physical_claim.clone());
        }
        match stage {
            "claim" => assert!(native.claim.is_none()),
            "observe" => {
                assert!(native.claim.as_ref().unwrap().sandbox_name.is_none());
                assert!(physical_claim.sandbox_name.is_some());
                assigned_claim = Some(physical_claim.clone());
            }
            "adopt" => {
                assert_eq!(native.claim.as_ref(), Some(&physical_claim));
                assert_eq!(assigned_claim.as_ref(), Some(&physical_claim));
                let disk = pools.disk.lock().unwrap().clone().unwrap();
                assert_eq!(disk.request, home.request);
                assert_eq!(disk.receipt.request_sha256, home.request.computed_sha256());
                let origin = disk.receipt.native_authority.as_ref().unwrap();
                assert_eq!(origin.claim, physical_claim);
                assert_eq!(origin.sandbox_uid, "member-uid");
                assert_eq!(origin.pvc_uid, "pvc-uid");
                adopted_disk = Some(disk);
            }
            _ => unreachable!(),
        }

        let phases = store.sandbox_phases("provisioning");
        let now = phases.server_time_ms().await.unwrap();
        assert_eq!(
            fixture.mongo.rows.update_one(
                doc! { "_id": original.resource_id(), "op_lease.op_fence": i64::try_from(context.lease.op_fence).unwrap() },
                doc! { "$set": { "op_lease.lease_until_ms": now - 1 } },
            ).await.unwrap().matched_count,
            1,
        );
        drop(worker);
        store = Arc::new(
            MongoSandboxStore::open(&fixture.mongo.client, &fixture.mongo.rows.namespace().db)
                .await
                .unwrap(),
        );
        let previous = store
            .read_admitted_sandbox_operation(
                &original.sandbox_id,
                layer2_core::sandbox_shard_id(original.resource_id()),
            )
            .await
            .unwrap()
            .unwrap();
        let member = format!("replacement-after-{stage}");
        let Confirmed::Applied(successor) = store
            .sandbox_phases("provisioning")
            .claim_expired_operation(&previous, &member, previous.owner_epoch + 1)
            .await
            .unwrap()
        else {
            panic!("takeover did not claim Create after the lost {stage} reply");
        };
        assert_eq!(successor.lease.op_id, original.lease.op_id);
        assert_eq!(successor.lease.originating_fence(), original.lease.op_fence);
        assert_eq!(successor.lease.op_fence, previous.lease.op_fence + 1);
        context = successor;
        image = &changed_default;
        policy.capacity_gib = 128;
    }

    let worker = fenced_native_pool_worker(&fixture, &store, &pools, &context, image, policy);
    fixture.context = context.clone();
    let receipt = fixture.execute(&worker).await.unwrap();
    assert_eq!(
        store
            .commit_cold_create(
                &context,
                &fixture.custody,
                receipt,
                &layer2_core::now_rfc3339()
            )
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let active = store
        .get_sandbox(&original.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    let home = active.lifecycle.home.as_ref().unwrap();
    assert!(home.request.scope.is_some());
    assert_eq!(
        home.request.policy.mode,
        layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2
    );
    assert!(home.request.policy.template_name.is_empty());
    assert!(home.request.policy.template_generation.is_empty());
    assert_eq!(home.request.computed_sha256(), home_digest.unwrap());
    let native = home.native_pool.as_ref().unwrap();
    assert_eq!(native.request, request.unwrap());
    assert_eq!(native.request.home, home.request);
    assert_eq!(native.claim, assigned_claim);
    assert_eq!(home.attachment(), adopted_disk);
    assert_eq!(home.receipt.as_ref().unwrap().storage_generation, "pvc-uid");
    let runtime = active.runtime.as_ref().unwrap();
    assert_eq!(runtime.runtime_version, native.request.pool.spec.image.uri);
    assert_eq!(runtime.runtime_version, admitted_image);
    assert_ne!(runtime.runtime_version, changed_default);
    assert_eq!(
        *pools.released_selections.as_ref().unwrap().lock().unwrap(),
        [admitted_image],
    );
    assert_eq!(
        pools
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| **call == "select")
            .count(),
        1
    );
    assert!(pools.failures.lock().unwrap().is_empty());
    fixture.mongo.drop_database().await;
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
    for interruption in ["claim", "observe", "adopt", "late-claim"] {
        retirement::exercise(interruption).await;
    }
}

#[tokio::test]
async fn claim_created_after_deletion_loses_database_cas_and_is_reconciled_without_credentials() {
    use crate::sandbox::home_native::next_cleanup;

    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let pools = pools(&harness, &[]);
    pools.delay_claim.store(true, Ordering::SeqCst);
    let now = start_time(&created);
    let (adapter, mut parent) =
        super::assignment::reserved_assignment(&harness, &created, pools.clone()).await;
    let store = harness.store.clone();
    let adapter = Arc::new(adapter);
    let slow = adapter.clone();
    let job = tokio::spawn(async move {
        super::assignment::save_assignment_claim(&store, &slow, &mut parent).await
    });
    tokio::time::timeout(Duration::from_secs(2), pools.entered.notified())
        .await
        .unwrap();
    let mut retiring = harness
        .service
        .delete(
            &caller("owner", [Capability::DeleteOwnSandbox]),
            &created.id,
        )
        .await
        .unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    for _ in 0..2 {
        let updated = next_cleanup(
            adapter.as_ref(),
            retiring.lifecycle.home.as_deref().unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
        retiring.lifecycle.home = Some(Box::new(updated));
        retiring.revision += 1;
        harness
            .store
            .save_sandbox(retiring.revision - 1, retiring.clone())
            .await
            .unwrap();
    }
    let home = retiring.lifecycle.home.as_mut().unwrap();
    assert!(home.native_pool.as_ref().unwrap().cleaned);
    home.released = true;
    let purge_at = rfc3339_at(now + Duration::from_secs(60));
    retiring.purge_after = Some(purge_at.clone());
    retiring.hydrate_operation_lease(None);
    retiring
        .transition(SandboxStatus::Retired, rfc3339_at(now), None)
        .unwrap();
    harness
        .store
        .save_sandbox(retiring.revision - 1, retiring.clone())
        .await
        .unwrap();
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
    let reconciler = crate::sandbox::reconciliation::SandboxReconciler::new(
        harness.store.clone(),
        adapter,
        Arc::new(harness.policy.clone()),
        "test".into(),
    );
    reconciler
        .initialize(now + Duration::from_secs(31))
        .await
        .unwrap();
    assert!(pools.claim.lock().unwrap().is_some());
    assert!(!pools.calls.lock().unwrap().contains(&"reclaim"));
    harness
        .store
        .purge_sandbox(&created.id, retiring.revision, &purge_at)
        .await
        .unwrap();
    reconciler
        .initialize(now + Duration::from_secs(61))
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

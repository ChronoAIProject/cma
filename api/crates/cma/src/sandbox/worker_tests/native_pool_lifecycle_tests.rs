use super::*;

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;
use crate::store::MongoSandboxStore;
use mongodb::bson::doc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_claim_restart_replays_every_persisted_stage_and_pins_default_image() {
    let fixture = ColdFixture::open(vec![], None).await;
    let original = &fixture.context;
    let pools = pools_with_store(
        Arc::new(fixture.mongo.store.clone()),
        &["claim", "observe", "adopt"],
    );
    let admitted_image = runtime_image();
    let changed_default = format!("registry.example/runtime@sha256:{}", "f".repeat(64));
    assert_ne!(admitted_image, changed_default);
    let mut context = original.clone();
    let mut store = Arc::new(fixture.mongo.store.clone());
    let mut image = admitted_image.as_str();
    let mut request = None;

    for stage in ["claim", "observe", "adopt"] {
        let worker = fenced_native_pool_worker(&fixture, &store, &pools, &context, image);
        let outcome = fixture.execute(&worker, &store, &context).await;
        assert!(
            matches!(outcome, Err(PhaseBError::RetryAfter(_))),
            "{stage}"
        );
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
        let native = home.native_pool.as_ref().unwrap();
        if let Some(original_request) = &request {
            assert_eq!(&native.request, original_request, "{stage}");
        } else {
            request = Some(native.request.clone());
        }
        let physical_claim = pools.claim.lock().unwrap().clone().unwrap();
        assert_eq!(physical_claim.request, native.request);
        match stage {
            "claim" => assert!(native.claim.is_none()),
            "observe" => assert!(native.claim.as_ref().unwrap().sandbox_name.is_none()),
            "adopt" => {
                assert_eq!(native.claim.as_ref(), Some(&physical_claim));
                assert!(pools.disk.lock().unwrap().is_some());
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
    }

    let worker = fenced_native_pool_worker(&fixture, &store, &pools, &context, image);
    let receipt = fixture.execute(&worker, &store, &context).await.unwrap();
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
    assert_eq!(home.request.policy.template_name, "remote-seed");
    assert_eq!(home.request.policy.template_generation, "remote-seed-uid");
    let native = home.native_pool.as_ref().unwrap();
    assert_eq!(native.request, request.unwrap());
    assert_eq!(native.request.home, home.request);
    assert_eq!(home.receipt.as_ref().unwrap().storage_generation, "pvc-uid");
    let runtime = active.runtime.as_ref().unwrap();
    assert_eq!(runtime.runtime_version, native.request.pool.spec.image.uri);
    assert_ne!(runtime.runtime_version, changed_default);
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
) -> Arc<SandboxWorker> {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = image.into();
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
        .with_home_policy(Some(home_tests::home_policy())),
    )
}

#[tokio::test]
async fn native_retirement_recovers_unpublished_claim_and_disk_then_cleans_before_home_release() {
    for interruption in ["claim", "observe", "adopt"] {
        let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
        let created = harness.create().await;
        let pools = pools(&harness, &[interruption, "cleanup"]);
        let now = start_time(&created);
        worker(&harness, pools.clone())
            .run_one(&created.id, now)
            .await
            .unwrap();
        assert!(harness.stored(&created.id).await.runtime.is_none());
        harness
            .service
            .delete(
                &caller("owner", [Capability::DeleteOwnSandbox]),
                &created.id,
            )
            .await
            .unwrap();
        for step in 1..12 {
            worker(&harness, pools.clone())
                .run_one(&created.id, now + Duration::from_secs(step * 31))
                .await
                .unwrap();
            if harness.stored(&created.id).await.status == SandboxStatus::Retired {
                break;
            }
        }
        let retired = harness.stored(&created.id).await;
        assert_eq!(retired.status, SandboxStatus::Retired, "{interruption}");
        let home = retired.lifecycle.home.unwrap();
        assert!(home.released && home.native_pool.unwrap().cleaned);
        assert!(pools.claim.lock().unwrap().is_none());
        assert!(pools.disk.lock().unwrap().is_none());
        assert!(!harness
            .actions
            .snapshot()
            .iter()
            .any(|v| v.starts_with("mint:")));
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
async fn native_provisioning_takeover_preserves_claim_and_reaches_active() {
    let h = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let created = h.create().await;
    let first = pools(&h, &["status"]);
    let mut policy = home_tests::home_policy();
    policy.mode = layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2;
    policy.template_name.clear();
    policy.template_generation.clear();
    let config = |holder| {
        SandboxWorkerConfig::new(holder, "test", runtime_image(), h.policy.clone())
            .with_home_policy(Some(policy.clone()))
    };
    let worker = worker_with_config(&h, first.clone(), config("first"));
    let id = created.id.clone();
    let now = start_time(&created);
    let task = tokio::spawn(async move { worker.run_one(&id, now).await });
    tokio::time::timeout(Duration::from_secs(5), first.entered.notified())
        .await
        .expect("provider did not reach runtime status");
    let original = h.stored(&created.id).await;
    assert!(original.runtime.is_none());
    let home = original.lifecycle.home.as_ref().unwrap();
    assert!(home.receipt.as_ref().unwrap().native_authority.is_some());
    let runtimes = h.backend.inventory().await.unwrap();
    assert_eq!(runtimes.len(), 1);
    let lease = original.work.lease.as_ref().unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    let successor = worker_with_config(&h, first.clone(), config("successor"));
    let takeover = stamp_time(&lease.expires_at);
    assert!(successor.run_one(&created.id, takeover).await.unwrap());
    let recovered = h.stored(&created.id).await;
    assert_eq!(recovered.lifecycle.home.as_ref(), Some(home));
    assert_eq!(
        recovered.runtime.as_ref().unwrap().runtime_id,
        runtimes[0].handle.as_str()
    );
    assert!(recovered.work.next_fence > original.work.next_fence);
    use layer2_core::sandbox::store::SandboxWorkerStore as _;
    let stale_authority = h
        .store
        .renew_sandbox_authority(
            &original,
            &rfc3339_at(takeover),
            &rfc3339_at(takeover + Duration::from_secs(5)),
        )
        .await
        .unwrap();
    assert!(
        stale_authority.is_none(),
        "replaced claim must lose renewal authority"
    );
    assert_eq!(h.stored(&created.id).await, recovered);
    assert_eq!(h.backend.inventory().await.unwrap(), runtimes);
    let mut now = takeover;
    for _ in 0..5 {
        if h.stored(&created.id).await.status == SandboxStatus::Active {
            break;
        }
        now += Duration::from_secs(1);
        successor.run_one(&created.id, now).await.unwrap();
    }
    let active = h.stored(&created.id).await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.lifecycle.home, recovered.lifecycle.home);
    assert_eq!(active.runtime, recovered.runtime);
    assert_eq!(h.backend.inventory().await.unwrap(), runtimes);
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

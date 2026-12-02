use super::*;
use layer3_adapter::hosted::HostedBackend;

fn worker(harness: &Harness, pools: Arc<Pools>) -> Arc<SandboxWorker> {
    let worker = super::worker(harness, pools);
    harness.install_numbered_fixture(&worker);
    worker
}

fn takeover_worker(
    harness: &Harness,
    pools: Arc<Pools>,
    config: SandboxWorkerConfig,
) -> Arc<SandboxWorker> {
    let worker = super::worker_with_config(harness, pools, config);
    harness.install_numbered_fixture(&worker);
    worker
}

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
    let worker = takeover_worker(&h, first.clone(), config("first"));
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
    let lease = original.in_flight_operation().unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    let successor = takeover_worker(&h, first.clone(), config("successor"));
    let takeover_ms = lease.lease_until_ms;
    let takeover = SystemTime::UNIX_EPOCH + Duration::from_millis(takeover_ms.try_into().unwrap());
    assert!(successor.run_one(&created.id, takeover).await.unwrap());
    let recovered = h.stored(&created.id).await;
    assert_eq!(recovered.lifecycle.home.as_ref(), Some(home));
    assert_eq!(
        recovered.runtime.as_ref().unwrap().runtime_id,
        runtimes[0].handle.as_str()
    );
    let recovered_lease = recovered.operation_lease().unwrap();
    assert!(recovered_lease.op_fence > lease.op_fence);
    assert_eq!(recovered_lease.op_id, lease.op_id);
    assert_eq!(
        recovered_lease.originating_fence(),
        lease.originating_fence()
    );
    assert_eq!(recovered_lease.owner_member, "successor");
    assert_eq!(
        h.store
            .record_numbered_cold_dispatch(&created.id, lease, None, takeover_ms),
        Err(SandboxStoreError::Conflict),
        "the replaced claim must lose authority to dispatch"
    );
    assert_eq!(
        h.store
            .renew_numbered_sandbox_lease(&created.id, lease, takeover_ms)
            .unwrap(),
        None,
        "the replaced claim must lose renewal authority"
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

use super::*;
use std::collections::VecDeque;

async fn setup_with_bound_candidate(
    count: usize,
) -> (std::sync::Arc<fixtures::Store>, SandboxReconciler) {
    use crate::sandbox::reconciliation::startup::targets::inventory_fixture::Homes;
    use layer2_core::sandbox::RuntimeBinding;
    use layer3_adapter::{
        codex::{CodexAdapter, CodexSandboxSpec},
        HomeVolumeStore,
    };

    let (store, mut reconciler) = setup(count, Duration::ZERO).await;
    let mut row = sandbox(0);
    let mut home = policy_tests::active(0, false).lifecycle.home.unwrap();
    let mut homes = Homes::new("bound", 0);
    home.request.scope = homes.allocation_scope();
    home.receipt.as_mut().unwrap().request_sha256 = home.request.computed_sha256();
    homes.rows.push(home.attachment().unwrap());
    row.lifecycle.home = Some(home);
    let config = CodexSandboxSpec::default();
    let image = config.deployment.image.uri.clone();
    let (adapter, _) = CodexAdapter::in_memory(config);
    reconciler.adapter = std::sync::Arc::new(adapter.with_home_volumes(std::sync::Arc::new(homes)));
    let spec = crate::sandbox::runtime_mapping::sandbox_spec(&row, "test").unwrap();
    let handle = reconciler.adapter.provision(&spec).await.unwrap();
    let status = reconciler.adapter.runtime_status(&handle).await.unwrap();
    row.lifecycle.runtime_generation_high_water = status.generation;
    row.runtime = Some(RuntimeBinding {
        runtime_id: handle.0,
        runtime_version: image,
        provision_generation: Some(status.generation),
        boot_id: Some(status.boot_id),
        bound_at: row.updated_at.clone(),
    });
    row.revision += 1;
    row.validate().unwrap();
    store.inner.save_sandbox(1, row).await.unwrap();
    (store, reconciler)
}

// Derived from the reviewer's two 100-minute starvation probes. Assert bounded
// recovery while the tail remains faulty, without granting orphan reclamation.
#[tokio::test(start_paused = true)]
async fn due_binding_recovers_within_four_slices_despite_a_persistent_tail_failure() {
    for (phase, key, expected_phase) in [
        ("runtime_fence", "sbx_orphan_probe", Phase::Runtimes),
        ("pause", "sbx_001", Phase::IdlePause),
    ] {
        let (store, reconciler) = setup_with_bound_candidate(2).await;
        let orphan = if phase == "runtime_fence" {
            Some(
                reconciler
                    .adapter
                    .provision(&SandboxSpec {
                        sandbox_id: key.into(),
                        ..Default::default()
                    })
                    .await
                    .unwrap(),
            )
        } else {
            None
        };
        store.fail("get", "sbx_000", Failure::Deadline);
        assert!(tokio::time::timeout(
            Duration::from_secs(1),
            reconciler.run_due(SystemTime::now())
        )
        .await
        .is_err());
        assert!(reconciler.binding_holds.contains("sbx_000"));
        for invocation in 1..=20 {
            tokio::time::advance(Duration::from_secs(300)).await;
            let reads_before = store
                .keys("direct_get")
                .iter()
                .filter(|id| *id == "sbx_000")
                .count();
            store.fail(phase, key, Failure::Unavailable);
            reach_tail_failure(&reconciler).await;
            assert_eq!(
                reconciler
                    .progress
                    .lock()
                    .await
                    .as_ref()
                    .unwrap()
                    .sweep
                    .phase,
                expected_phase
            );
            if invocation >= 2 {
                assert!(!reconciler.binding_holds.contains("sbx_000"));
                // Scoped processing reads the binding lease, then fences publication.
                // A completed pass must inspect the bound candidate on every refresh.
                assert_eq!(
                    store
                        .keys("direct_get")
                        .iter()
                        .filter(|id| *id == "sbx_000")
                        .count()
                        - reads_before,
                    2,
                    "refresh {invocation} must read the lease and fence publication"
                );
            }
            if let Some(orphan) = &orphan {
                assert!(reconciler
                    .adapter
                    .runtime_inventory()
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| &r.handle == orphan));
            }
        }
        complete(&reconciler).await;
        assert!(!reconciler.binding_holds.contains("sbx_000"));
    }
}

#[tokio::test(start_paused = true)]
async fn incomplete_refresh_authority_keeps_the_uncertain_cleanup_item_retained() {
    for failure in [Failure::Corrupt, Failure::Unavailable, Failure::Deadline] {
        let (store, reconciler) = setup(4, Duration::ZERO).await;
        let orphan = reconciler
            .adapter
            .provision(&SandboxSpec {
                sandbox_id: "sbx_orphan".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        store.fail("runtime_fence", "sbx_orphan", Failure::Unavailable);
        assert!(reconciler.run_due(SystemTime::now()).await.is_err());
        store.fail("authority", "sbx_001", failure);
        assert!(reconciler.run_due(SystemTime::now()).await.is_err());
        assert_eq!(store.keys("runtime_fence"), ["sbx_orphan"]);
        assert!(reconciler
            .adapter
            .runtime_inventory()
            .await
            .unwrap()
            .iter()
            .any(|r| r.handle == orphan));
        store.fail("runtime_fence", "sbx_orphan", Failure::Unavailable);
        assert!(reconciler.run_due(SystemTime::now()).await.is_err());
        assert_eq!(
            store.keys("authority"),
            ["start", "sbx_001", "start", "sbx_001", "sbx_001"]
        );
        assert_eq!(store.keys("runtime_fence"), ["sbx_orphan", "sbx_orphan"]);
    }
}

#[tokio::test(start_paused = true)]
async fn cancellation_during_refresh_retains_both_cursors_and_binding_protection() {
    let (store, reconciler) = setup_with_bound_candidate(2).await;
    store.fail("pause", "sbx_001", Failure::Unavailable);
    assert!(reconciler.run_due(SystemTime::now()).await.is_err());
    store.fail("get", "sbx_000", Failure::Deadline);
    assert!(tokio::time::timeout(
        Duration::from_secs(1),
        reconciler.run_due(SystemTime::now())
    )
    .await
    .is_err());
    {
        let progress = reconciler.progress.lock().await;
        let progress = progress.as_ref().unwrap();
        assert_eq!(progress.sweep.phase, Phase::IdlePause);
        assert_eq!(
            progress
                .binding_refresh
                .as_ref()
                .unwrap()
                .scoped_binding_cursor,
            None
        );
    }
    assert!(reconciler.binding_holds.contains("sbx_000"));
    tokio::time::advance(Duration::from_secs(30)).await;
    for _ in 0..2 {
        store.fail("pause", "sbx_001", Failure::Unavailable);
        reach_tail_failure(&reconciler).await;
    }
    assert!(!reconciler.binding_holds.contains("sbx_000"));
    assert_eq!(
        store
            .keys("pause")
            .iter()
            .filter(|id| *id == "sbx_000")
            .count(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn a_new_hold_during_refresh_blocks_each_retained_admission_boundary() {
    for phase in [Phase::Profiles, Phase::ManualUpdate, Phase::IdlePause] {
        let (store, reconciler) = setup_with_bound_candidate(1).await;
        // Retain a candidate between its profile/update/pause stages.
        *reconciler.progress.lock().await = Some(Progress {
            sweep: Sweep {
                phase,
                maintenance: cma_sandbox_ops::reconciliation_maintenance::MaintenanceProgress::from_candidates(VecDeque::from([sandbox(0).id]), true),
                ..Default::default()
            },
            refresh_required: true,
            ..Default::default()
        });
        store.fail("get", "sbx_000", Failure::Unavailable);
        assert!(matches!(
            reconciler.run_due(SystemTime::now()).await,
            Err(SandboxStoreError::Unavailable(_))
        ));
        complete(&reconciler).await;
        assert!(reconciler.binding_holds.contains("sbx_000"));
        assert_eq!(store.keys("direct_get"), ["sbx_000"]);
        // A hold on this Sandbox alone still permits a manual-update lookup.
        let expected_reads = if phase == Phase::IdlePause { 1 } else { 2 };
        assert_eq!(store.keys("get"), vec!["sbx_000"; expected_reads]);
        assert!(store.keys("rotation_scheduled").is_empty());
        assert!(store.keys("pause").is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn a_refresh_that_exhausts_the_slice_still_gives_the_tail_its_next_opportunity() {
    let (store, reconciler) = setup(8, Duration::from_secs(2)).await;
    *reconciler.progress.lock().await = Some(Progress {
        sweep: Sweep {
            phase: Phase::IdlePause,
            maintenance: cma_sandbox_ops::reconciliation_maintenance::MaintenanceProgress::from_candidates(VecDeque::from([sandbox(7).id]), true),
            ..Default::default()
        },
        refresh_required: true,
        ..Default::default()
    });
    for invocation in 1..=3 {
        let started = Instant::now();
        let done = reconciler.run_due(SystemTime::now()).await.unwrap();
        assert!(started.elapsed() <= SLICE + OPERATION);
        if done {
            break;
        }
        assert!(invocation < 3);
    }
    assert_eq!(store.keys("pause"), ["sbx_007"]);
    assert_eq!(
        store.keys("authority"),
        ["start", "sbx_001", "sbx_003", "sbx_005"]
    );
}

// A retained cleanup item must be reached within four bounded slices.
async fn reach_tail_failure(reconciler: &SandboxReconciler) {
    for _ in 0..4 {
        let started = Instant::now();
        let result = reconciler.run_due(SystemTime::now()).await;
        assert!(started.elapsed() <= SLICE + OPERATION);
        match result {
            Err(_) => return,
            Ok(false) => {}
            Ok(true) => panic!("faulty tail completed"),
        }
    }
    panic!("reserved binding starved retained cleanup");
}

mod slow_inventory {
    use layer3_adapter::{
        hosted::HostedBackend,
        provider::ProviderSandboxRequest,
        wire::{RequestFrame, ResponseFrame},
        Result, RuntimeHandle, RuntimeObservation,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tokio::sync::{Mutex, Notify};

    pub(super) struct SlowInventory {
        pub(super) runtimes: Mutex<Vec<RuntimeObservation>>,
        pub(super) reads: AtomicUsize,
        pub(super) ended: AtomicUsize,
        pub(super) finish: Notify,
    }

    struct Read<'a>(&'a AtomicUsize);

    impl Drop for Read<'_> {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[async_trait::async_trait]
    impl HostedBackend for SlowInventory {
        async fn inventory(&self) -> Result<Vec<RuntimeObservation>> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            let _read = Read(&self.ended);
            self.finish.notified().await;
            Ok(self.runtimes.lock().await.clone())
        }

        async fn reclaim(&self, observed: &RuntimeObservation) -> Result<()> {
            self.runtimes.lock().await.retain(|entry| entry != observed);
            Ok(())
        }

        async fn provision(&self, _: ProviderSandboxRequest) -> Result<RuntimeHandle> {
            unreachable!("inventory fixture")
        }

        async fn exchange(&self, _: &RuntimeHandle, _: RequestFrame) -> Result<ResponseFrame> {
            unreachable!("inventory fixture")
        }

        async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
            unreachable!("inventory fixture")
        }
    }

    pub(super) fn provider() -> Arc<SlowInventory> {
        Arc::new(SlowInventory {
            runtimes: Mutex::new(vec![RuntimeObservation {
                sandbox_id: "sbx_slow_orphan".into(),
                generation: 1,
                handle: RuntimeHandle("agent-sandbox:slow-orphan:slow-uid".into()),
                image_sha256: "a".repeat(43),
                spec_fingerprint: "b".repeat(43),
                runtime_contract: "4".into(),
                lifecycle: layer3_adapter::RuntimeLifecycle {
                    state: "stopped".into(),
                    reason: None,
                },
            }]),
            reads: AtomicUsize::new(0),
            ended: AtomicUsize::new(0),
            finish: Notify::new(),
        })
    }
}

pub(in crate::sandbox::reconciliation::sweep) async fn resumes_slow_fleet_inventory() {
    use crate::agent_manager::shard_router::DispatchRouting;
    use layer2_core::agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::SandboxPolicy;
    use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
    use mongodb::bson::{doc, DateTime, Document};
    use std::sync::{atomic::Ordering, Arc};

    let (db, store, _) = super::fixtures::mongo::traced_mongo().await;
    let store = Arc::new(store);
    let backend = slow_inventory::provider();
    let adapter = Arc::new(CodexAdapter::new(
        backend.clone(),
        CodexSandboxSpec::default(),
    ));
    let make_replica = |member: &str| {
        let (router, routing) = DispatchRouting::standalone(member.into());
        let now = Instant::now();
        router
            .replace_membership(
                &MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence: 1,
                    routing_generation: 1,
                    membership: Membership {
                        now_ms: 0,
                        members: vec![Member {
                            instance_id: member.into(),
                            protocol: PROTOCOL_VERSION,
                            relay_address: "https://example.invalid".into(),
                            expires_at_ms: 120_000,
                            draining: false,
                            owned_agents: 0,
                            max_owned_agents: 8,
                        }],
                    },
                    sample_started_at: now,
                    valid_until: now + Duration::from_secs(120),
                }),
                now,
            )
            .unwrap();
        let reconciler = SandboxReconciler::new(
            store.clone(),
            adapter.clone(),
            Arc::new(SandboxPolicy::default()),
            "fixture-slow-sweep".into(),
        )
        .with_dispatch_routing(routing, store.clone(), false);
        (router, reconciler)
    };
    let (router, leader) = make_replica("fixture-a");
    for _ in 0..2 {
        assert!(matches!(leader.run_due(SystemTime::now()).await,
            Err(SandboxStoreError::Unavailable(reason)) if reason.contains("maintenance operation deadline")));
        assert_eq!(backend.reads.load(Ordering::Relaxed), 1);
        assert_eq!(backend.ended.load(Ordering::Relaxed), 0);
        assert_eq!(backend.runtimes.lock().await.len(), 1);
    }
    router.drain();
    assert!(!leader.run_due(SystemTime::now()).await.unwrap());
    assert_eq!(backend.ended.load(Ordering::Relaxed), 1);

    let result = db
        .collection::<Document>("native_cold_pool_retirements")
        .update_one(
            doc! {"_id": {"deployment": "fixture-slow-sweep", "orphan_reconciliation": true}},
            doc! {"$set": {"lease_until": DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
    let (_, successor) = make_replica("fixture-b");
    assert!(matches!(successor.run_due(SystemTime::now()).await,
        Err(SandboxStoreError::Unavailable(reason)) if reason.contains("maintenance operation deadline")));
    assert_eq!(backend.reads.load(Ordering::Relaxed), 2);
    backend.finish.notify_one();
    super::fixtures::mongo::finish(&successor).await;
    assert_eq!(backend.reads.load(Ordering::Relaxed), 2);
    assert_eq!(backend.ended.load(Ordering::Relaxed), 2);
    assert!(backend.runtimes.lock().await.is_empty());
    db.drop().await.unwrap();
}

pub(in crate::sandbox::reconciliation::sweep) async fn malformed_global_claims_hold_orphans() {
    use super::fixtures::mongo::*;
    use crate::agent_manager::shard_router::DispatchRouting;
    use layer2_core::sandbox::store::SandboxReconciliationStore;
    use mongodb::bson::{doc, Bson, DateTime, Document};
    use std::sync::Arc;

    let (db, store, _) = traced_mongo().await;
    let store = Arc::new(store);
    let routing = DispatchRouting::fixture();
    let placement = routing.snapshot(Instant::now()).unwrap();
    let scope = placement.work_scope().unwrap();
    let (reconciler, orphan) = reconciler(store.clone(), routing, false).await;
    let rows = db.collection::<Document>("native_cold_pool_retirements");
    let key = doc! {"_id": {"deployment": "test", "orphan_reconciliation": true}};
    let fence = store
        .claim_global_reconciliation("test", &scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fence, 1);
    let saved = rows.find_one(key.clone()).await.unwrap().unwrap();
    assert_eq!(
        store
            .claim_global_reconciliation("test", &scope)
            .await
            .unwrap(),
        Some(fence)
    );
    assert!(store
        .confirm_global_reconciliation("test", &scope, fence)
        .await
        .unwrap());
    let past = DateTime::from_millis(0);
    for invalid in [
        Some(doc! {"lease_until": Bson::Null}),
        Some(doc! {"lease_until": Bson::MaxKey}),
        Some(doc! {"lease_until": [past]}),
        Some(doc! {"member": [scope.member_instance_id]}),
        Some(doc! {"placement": [scope.placement_revision as i64]}),
        Some(doc! {"fence": [fence as i64]}),
        Some(doc! {"fence": 0_i64}),
        None,
    ] {
        let mut damaged = saved.clone();
        if let Some(invalid) = invalid {
            damaged.extend(invalid);
        } else {
            damaged.remove("lease_until");
        }
        rows.replace_one(key.clone(), &damaged).await.unwrap();
        assert!(store
            .claim_global_reconciliation("test", &scope)
            .await
            .unwrap()
            .is_none());
        assert!(!store
            .confirm_global_reconciliation("test", &scope, fence)
            .await
            .unwrap());
        finish(&reconciler).await;
        assert!(contains_runtime(&reconciler, &orphan).await);
        assert_eq!(rows.find_one(key.clone()).await.unwrap().unwrap(), damaged);
    }
    let mut repaired = saved;
    repaired.insert("lease_until", past);
    rows.replace_one(key, repaired).await.unwrap();
    let successor = layer2_core::agent_ownership::WorkScope {
        member_instance_id: "fixture-successor",
        placement_revision: scope.placement_revision + 1,
        ..scope
    };
    let new_fence = store
        .claim_global_reconciliation("test", &successor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(new_fence, fence + 1);
    assert!(!store
        .confirm_global_reconciliation("test", &scope, fence)
        .await
        .unwrap());
    assert!(store
        .confirm_global_reconciliation("test", &successor, new_fence)
        .await
        .unwrap());
    rows.update_one(
        doc! {"_id.orphan_reconciliation": true},
        doc! {"$set": {"lease_until": past}},
    )
    .await
    .unwrap();
    finish(&reconciler).await;
    assert!(!contains_runtime(&reconciler, &orphan).await);
    db.drop().await.unwrap();
}

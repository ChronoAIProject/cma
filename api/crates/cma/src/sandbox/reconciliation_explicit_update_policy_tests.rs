use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    Sandbox, SandboxHome, SandboxHomeRecovery, SandboxNativePool, SandboxStatus,
};
use layer3_adapter::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope, RuntimeImage,
    RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
};

fn retained(index: usize, paused: bool) -> Sandbox {
    let mut row = active(index, false);
    row.work.settle(row.updated_at.clone());
    row.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:member:sandbox-uid".into();
    row.lifecycle.home = Some(Box::new(home(&row.id)));
    if paused {
        row.status = SandboxStatus::Paused;
        row.lifecycle.suspended_runtime = row.runtime.take().map(Box::new);
        row.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
            home_identity: row
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            source_generation: row.lifecycle.runtime_generation_high_water,
            resume_pause: None,
        }));
    }
    row.validate().unwrap();
    row
}

async fn update_sweep(grace: bool) -> (Arc<fixtures::Store>, SandboxReconciler) {
    let (_, policy, settings) = live().await;
    if grace {
        enable(&settings, now(), 900);
    }
    let (store, mut reconciler) = setup(0, Duration::ZERO).await;
    reconciler.policy = policy.policy;
    // Exercise the real policy/candidate/update admissions. Native provider
    // adoption is covered separately; these valid retained records have no I/O.
    let mut progress = Progress::default();
    progress.sweep.phase = Phase::Policy;
    *reconciler.progress.lock().await = Some(progress);
    (store, reconciler)
}

async fn queue(store: &impl SandboxStore, mut row: Sandbox, automatic: bool) -> Sandbox {
    store.create_sandbox(row.clone()).await.unwrap();
    let revision = row.revision;
    row.request_runtime_update("image-v2".into(), automatic, rfc3339_at(now()))
        .unwrap();
    store.save_sandbox(revision, row.clone()).await.unwrap();
    row
}

#[tokio::test(start_paused = true)]
async fn explicit_updates_scan_past_unrelated_and_automatic_rows_when_auto_pause_is_off_or_in_grace(
) {
    for grace in [false, true] {
        for paused in [false, true] {
            let (store, reconciler) = update_sweep(grace).await;
            let unrelated = retained(0, true);
            store.create_sandbox(unrelated.clone()).await.unwrap();
            let automatic = queue(store.as_ref(), retained(1, true), true).await;
            let explicit = queue(store.as_ref(), retained(2, paused), false).await;
            let original_home = explicit.lifecycle.home.clone();
            assert!(reconciler.run_due(now()).await.unwrap());
            assert_eq!(store.keys("candidates"), ["start", "sbx_001"]);
            assert!(store.keys("pause").is_empty());
            assert_eq!(
                store.get_sandbox(&unrelated.id).await.unwrap(),
                Some(unrelated)
            );
            assert_eq!(
                store.get_sandbox(&automatic.id).await.unwrap(),
                Some(automatic)
            );
            let admitted = store.get_sandbox(&explicit.id).await.unwrap().unwrap();
            assert_eq!(admitted.lifecycle.home, original_home);
            let lease = admitted.in_flight_operation().expect("admitted operation");
            assert_eq!(lease.phase, OpExecPhase::Executing);
            let request = admitted.runtime_update_request().unwrap();
            if paused {
                assert_eq!(admitted.status, SandboxStatus::Reviving);
                assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
                assert_eq!(admitted.pending_followup_update(), Some("image-v2"));
                assert!(request.started_at.is_none());
            } else {
                assert_eq!(admitted.status, SandboxStatus::Rotating);
                assert_eq!(lease.op_kind, MajorOpKind::UpdateSandboxImage);
                assert_eq!(admitted.admitted_runtime_update_target(), Some("image-v2"));
                assert!(request.started_at.is_some());
            }
            assert!(!request.automatic);
            assert!(request.completed_at.is_none());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn explicit_updates_do_not_override_platform_spend_stop() {
    let (store, reconciler) = update_sweep(false).await;
    let reconciler = reconciler.with_platform_spend(Arc::new(Platform(Some(true))));
    let queued = queue(store.as_ref(), retained(0, true), false).await;
    assert!(reconciler.run_due(now()).await.unwrap());
    assert_eq!(store.get_sandbox(&queued.id).await.unwrap(), Some(queued));
}

#[tokio::test(start_paused = true)]
async fn explicit_updates_defer_to_existing_worker_ownership() {
    let (store, reconciler) = update_sweep(false).await;
    let queued = queue(store.as_ref(), retained(0, false), false).await;
    let revision = queued.revision;
    let admitted = already_admitted_update(queued);
    store
        .save_sandbox(revision, admitted.clone())
        .await
        .unwrap();
    assert!(reconciler.run_due(now()).await.unwrap());
    assert_eq!(
        store.get_sandbox(&admitted.id).await.unwrap(),
        Some(admitted)
    );
}

fn already_admitted_update(mut row: Sandbox) -> Sandbox {
    let at = now();
    let stamp = rfc3339_at(at);
    let now_ms = i64::try_from(
        at.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let lease = ActiveOpLease::successor(
        row.operation_lease(),
        format!("image-update:{}", row.id),
        MajorOpKind::UpdateSandboxImage,
        "existing-worker".into(),
        now_ms,
    )
    .expect("valid in-flight update custody");
    row.begin_image_rotation("image-v2".into(), stamp, lease.clone())
        .unwrap();
    assert_eq!(row.in_flight_operation(), Some(&lease));
    row
}

fn home(id: &layer2_core::SandboxId) -> SandboxHome {
    use layer3_adapter::agent_sandbox::*;
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "standard-rwo".into(),
        capacity_gib: 8,
        template_name: String::new(),
        template_generation: String::new(),
    };
    let mut home = SandboxHome::reserve(id, policy.clone()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &["attachment-test", "default", "runtime"],
        )
        .unwrap(),
    );
    let request = NativePoolClaimRequest {
        pool: NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                image: RuntimeImage {
                    uri: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                    labels: std::collections::BTreeMap::from([
                        (
                            RUNTIME_CONTRACT_LABEL.into(),
                            RUNTIME_CONTRACT_VERSION.into(),
                        ),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: policy,
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "a".repeat(64),
        },
        home: home.request.clone(),
        runtime_generation: 1,
    };
    let claim = NativePoolClaim {
        request: request.clone(),
        name: "claim".into(),
        uid: "claim-uid".into(),
        resource_version: "1".into(),
        sandbox_name: Some("member".into()),
    };
    home.native_pool = Some(Box::new(SandboxNativePool {
        request,
        claim: Some(claim.clone()),
        cleanup: None,
        cleaned: false,
    }));
    home.bind(HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin {
            claim,
            sandbox_uid: "sandbox-uid".into(),
            pvc_uid: "pvc-uid".into(),
        })),
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "home-member".into(),
        storage_generation: "pvc-uid".into(),
    })
    .unwrap();
    home
}

pub(in crate::sandbox::reconciliation::sweep) async fn mongo_explicit_update_owner() {
    use super::fixtures::mongo::{reconciler, traced_mongo};
    use crate::agent_manager::shard_router::DispatchRouting;

    let (db, store, _) = traced_mongo().await;
    let store = Arc::new(store.with_managed_runtime_version("image-v2".into()));
    use mongodb::bson::{doc, serialize_to_document, Document};

    let queued = queue(store.as_ref(), retained(0, false), false).await;
    let revision = queued.revision;
    let row = already_admitted_update(queued);
    store.save_sandbox(revision, row.clone()).await.unwrap();
    let seeded = db
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": row.id.as_str(), "revision": i64::try_from(row.revision).unwrap()},
            doc! {"$set": {
                "op_lease": serialize_to_document(row.in_flight_operation().unwrap()).unwrap(),
                "rollback_image": row.lifecycle.rollback_image.as_deref().unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(seeded.matched_count, 1);
    assert_eq!(
        store.get_sandbox(&row.id).await.unwrap().as_ref(),
        Some(&row)
    );
    let (candidate, orphan) = reconciler(store.clone(), DispatchRouting::fixture(), false).await;
    candidate
        .reconcile_runtime_update(&row.id, now())
        .await
        .unwrap();
    assert_eq!(store.get_sandbox(&row.id).await.unwrap(), Some(row));
    assert!(super::fixtures::mongo::contains_runtime(&candidate, &orphan).await);
    db.drop().await.unwrap();
}

pub(in crate::sandbox::reconciliation::sweep) async fn mongo_release_drift() {
    use super::fixtures::mongo::{reconciler, traced_mongo};
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::warm_pools::tests::runtime_pointer::released_source::ControlledSource;
    use layer3_adapter::ReleasedRuntime;

    let (db, store, _) = traced_mongo().await;
    let release = |revision| ReleasedRuntime {
        lane_revisions: None,
        revision,
        agent: format!("fixture-release-{revision}"),
        machine: None,
    };
    let source = Arc::new(ControlledSource::new(release(1)));
    let store = Arc::new(store.with_released_runtime(source.clone()));
    let active = retained(0, false);
    let paused = retained(1, true);
    for row in [&active, &paused] {
        store.create_sandbox(row.clone()).await.unwrap();
    }
    let (candidate, orphan) = reconciler(store.clone(), DispatchRouting::fixture(), false).await;
    let second = layer2_core::seconds_from_rfc3339("2026-09-06T18:00:00Z").unwrap();
    for (revision, seconds) in [(2, second), (3, second + 86_400)] {
        source.refresh_to(release(revision));
        let boundary = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        for row in [&active, &paused] {
            assert!(!candidate
                .reconcile_runtime_update(&row.id, boundary)
                .await
                .unwrap());
            assert_eq!(
                store.get_sandbox(&row.id).await.unwrap().as_ref(),
                Some(row)
            );
        }
    }
    assert!(source.take_calls().is_empty());
    assert!(super::fixtures::mongo::contains_runtime(&candidate, &orphan).await);
    db.drop().await.unwrap();
}

pub(in crate::sandbox::reconciliation::sweep) async fn mongo_spend_lift() {
    use super::fixtures::mongo::{reconciler, traced_mongo};
    use crate::agent_manager::shard_router::DispatchRouting;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Spend(AtomicBool);
    #[async_trait::async_trait]
    impl crate::sandbox::reconciliation::platform::PlatformSpendSweep for Spend {
        async fn evaluate_platform_spend(
            &self,
            _: u64,
        ) -> Result<Option<bool>, layer2_core::budget::BudgetError> {
            Ok(Some(self.0.load(Ordering::Relaxed)))
        }
    }

    let (db, store, _) = traced_mongo().await;
    let store = Arc::new(store.with_managed_runtime_version("image-v2".into()));
    let unrelated = retained(0, true);
    let mut manual = retained(1, false);
    for row in [&unrelated, &manual] {
        store.create_sandbox(row.clone()).await.unwrap();
    }
    let revision = manual.revision;
    manual
        .request_runtime_update("image-v2".into(), false, rfc3339_at(now()))
        .unwrap();
    store.save_sandbox(revision, manual.clone()).await.unwrap();
    let (candidate, orphan) = reconciler(store.clone(), DispatchRouting::fixture(), false).await;
    let spend = Arc::new(Spend(AtomicBool::new(true)));
    let candidate = candidate.with_platform_spend(spend.clone());
    let run = |id| Sweep {
        phase: Phase::ManualUpdate,
        candidates: VecDeque::from([id]),
        ..Sweep::default()
    };
    for row in [&manual, &unrelated] {
        let mut sweep = run(row.id.clone());
        sweep
            .step_maintenance(&candidate, now(), None)
            .await
            .unwrap();
        assert_eq!(sweep.phase, Phase::IdlePause);
        assert_eq!(
            store.get_sandbox(&row.id).await.unwrap().as_ref(),
            Some(row)
        );
    }

    spend.0.store(false, Ordering::Relaxed);
    let later = now() + Duration::from_secs(16);
    for row in [&manual, &unrelated] {
        let mut sweep = run(row.id.clone());
        sweep
            .step_maintenance(&candidate, later, None)
            .await
            .unwrap();
    }
    assert_eq!(
        store.get_sandbox(&unrelated.id).await.unwrap(),
        Some(unrelated)
    );
    let resumed = store.get_sandbox(&manual.id).await.unwrap().unwrap();
    assert_eq!(resumed.admitted_runtime_update_target(), Some("image-v2"));
    assert_eq!(resumed.lifecycle.home, manual.lifecycle.home);
    assert!(super::fixtures::mongo::contains_runtime(&candidate, &orphan).await);
    db.drop().await.unwrap();
}

pub(in crate::sandbox::reconciliation::sweep) async fn rollback_takeover() {
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, FencedTimeoutGuard, Outcome, RollbackCause, TimeoutPersistence,
    };
    use crate::sandbox::worker_tests::harness::fenced_mongo::{
        allocation_proof, Fixture, LeaseTiming,
    };
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::store::SandboxReconciliationStore;
    use mongodb::bson::doc;

    let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ElapsedBudget).await;
    let phases = fixture.store.sandbox_phases("reviving");
    let cause = RollbackCause::Deadline;
    assert_eq!(
        phases
            .mark_fencing_rollback(&fixture.ctx, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    let image = "fixture-original-image";
    let expiry = fixture.now_ms - 1;
    let id = &fixture.ctx.sandbox_id;
    let select = doc! {"_id": id.as_str()};
    let staged = fixture
        .rows
        .update_one(
            select.clone(),
            doc! {"$set": {
                "op_lease.lease_until_ms": expiry,
                "runtime_version": image,
            }},
        )
        .await
        .unwrap();
    assert_eq!(staged.modified_count, 1);
    let incumbent = fixture
        .store
        .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incumbent.lease.phase, OpExecPhase::FencingRollback);
    let old = WorkScope {
        member_instance_id: &incumbent.lease.owner_member,
        protocol: PROTOCOL_VERSION,
        placement_revision: 1,
        buckets: &[],
    };
    let buckets = [layer2_core::sandbox_shard_id(id.as_str())];
    let next = WorkScope {
        member_instance_id: "fixture-successor",
        placement_revision: 2,
        buckets: &buckets,
        ..old
    };
    assert!(!fixture
        .store
        .has_due_sandbox_operation(&old, id)
        .await
        .unwrap());
    assert!(fixture
        .store
        .has_due_sandbox_operation(&next, id)
        .await
        .unwrap());
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(
            &incumbent,
            next.member_instance_id,
            incumbent.owner_epoch + 1,
        )
        .await
        .unwrap()
    else {
        panic!("expired rollback did not transfer");
    };
    assert_eq!(successor.lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(
        successor.lease.deadline_at_ms,
        incumbent.lease.deadline_at_ms
    );
    assert_eq!(successor.quiescence_key(), incumbent.quiescence_key());
    let old_proof = allocation_proof(&incumbent, 0).unwrap();
    assert_eq!(
        phases
            .commit_rollback_phase(
                &incumbent,
                old_proof,
                cause,
                doc! {"$set": {"status": "paused"}},
            )
            .await
            .unwrap(),
        Confirmed::StaleFence,
    );
    let now = || fixture.now_ms;
    let outcome = FencedTimeoutGuard::new(&phases, &now)
        .run(
            &successor,
            async { panic!("takeover must resume rollback") },
            async |ctx| {
                let row = fixture
                    .rows
                    .find_one(select.clone())
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(row.get_str("runtime_version").unwrap(), image);
                Ok(allocation_proof(ctx, 0))
            },
            async |()| panic!("a rollback cannot publish Phase C"),
            async |proof, cause| {
                phases
                    .commit_rollback_phase(
                        &successor,
                        proof,
                        cause,
                        doc! {"$set": {"status": "paused"}},
                    )
                    .await
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::RolledBack);
    let saved = fixture.rows.find_one(select).await.unwrap().unwrap();
    assert_eq!(saved.get_str("status").unwrap(), "paused");
    assert_eq!(saved.get_str("runtime_version").unwrap(), image);
    fixture.drop_database().await;
}

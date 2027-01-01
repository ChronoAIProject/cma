use super::super::recovery_tests::home;
use super::*;
use std::collections::VecDeque;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxHomeRecovery, SandboxStatus};

fn retained(index: usize, paused: bool) -> Sandbox {
    let mut row = active(index, false);
    row.work.settle(row.updated_at.clone());
    let runtime = row.runtime.as_mut().unwrap();
    runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    // Keep this case's native retained row exactly as before `active()` gained a Home.
    runtime.boot_id = None;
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

async fn queue(store: &impl SandboxStore, row: Sandbox, automatic: bool) -> Sandbox {
    queue_to(store, row, automatic, "image-v2").await
}

/// An owner update pins an exact image. From Paused it becomes the follow-up
/// of a same-image Revive, which records only a digest-pinned image.
fn pinned_target() -> String {
    format!("registry.example/runtime@sha256:{}", "b".repeat(64))
}

async fn queue_to(
    store: &impl SandboxStore,
    mut row: Sandbox,
    automatic: bool,
    target: &str,
) -> Sandbox {
    store.create_sandbox(row.clone()).await.unwrap();
    let revision = row.revision;
    row.request_runtime_update(target.into(), false, rfc3339_at(now()))
        .unwrap();
    if automatic {
        // New automatic requests are refused. A retained row from before
        // automatic rotation was deleted still carries its original flag.
        row.lifecycle
            .runtime_update
            .as_mut()
            .and_then(|state| state.request.as_mut())
            .unwrap()
            .automatic = true;
        row.validate().unwrap();
    }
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
            let target = pinned_target();
            let explicit = queue_to(store.as_ref(), retained(2, paused), false, &target).await;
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
            let lease = admitted.in_flight_operation().unwrap_or_else(|| {
                panic!(
                    "admitted operation (grace={grace}, paused={paused}): status={:?} request={:?} work={:?}",
                    admitted.status,
                    admitted.runtime_update_request(),
                    admitted.work,
                )
            });
            assert_eq!(lease.phase, OpExecPhase::Executing);
            let request = admitted.runtime_update_request().unwrap();
            if paused {
                assert_eq!(admitted.status, SandboxStatus::Reviving);
                assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
                assert_eq!(admitted.pending_followup_update(), Some(target.as_str()));
                assert!(request.started_at.is_none());
            } else {
                assert_eq!(admitted.status, SandboxStatus::Rotating);
                assert_eq!(lease.op_kind, MajorOpKind::UpdateSandboxImage);
                assert_eq!(
                    admitted.admitted_runtime_update_target(),
                    Some(target.as_str())
                );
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
    let incumbent = competing_pause(queued);
    *store.rotation_race.lock().unwrap() = Some(incumbent.clone());
    assert!(reconciler.run_due(now()).await.unwrap());
    assert!(store.rotation_race.lock().unwrap().is_none());
    assert!(store.keys("rotation_scheduled").is_empty());
    assert_eq!(
        store.get_sandbox(&incumbent.id).await.unwrap(),
        Some(incumbent)
    );
}

fn competing_pause(mut row: Sandbox) -> Sandbox {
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
        format!("owner-pause:{}", row.id),
        MajorOpKind::PauseSandbox,
        "existing-worker".into(),
        now_ms,
    )
    .expect("valid competing custody");
    row.begin_pause(stamp, None, lease.clone()).unwrap();
    assert_eq!(row.in_flight_operation(), Some(&lease));
    row
}

pub(in crate::sandbox::reconciliation::sweep) async fn mongo_explicit_update_owner() {
    use super::fixtures::mongo::{reconciler, traced_mongo};
    use crate::agent_manager::shard_router::DispatchRouting;
    use cma_am_mongo_primitives::guarded::FenceCheck;
    use layer2_core::sandbox::store::{
        SandboxEventStore, SandboxImageRotationRequest, SandboxLifecycleCommand,
        SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult,
        SandboxLifecycleCommandStore, SandboxMaintenanceOutcome, SandboxMaintenanceStore,
    };
    use mongodb::bson::doc;

    let (db, store, _) = traced_mongo().await;
    let store = Arc::new(store.with_managed_runtime_version("image-v2".into()));
    store.install_sandbox_admission_routing_fixture().unwrap();
    let mut active = retained(0, false);
    active.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
    let queued = queue(store.as_ref(), active, false).await;
    let requested_at = rfc3339_at(now());
    let request = SandboxImageRotationRequest {
        sandbox_id: queued.id.clone(),
        requested_at: requested_at.clone(),
        expected_runtime_version: queued
            .runtime_update_request()
            .unwrap()
            .target_version
            .clone(),
    };
    let SandboxLifecycleCommandResult::Accepted(pause) = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            queued.id.clone(),
            queued.owner.clone(),
            requested_at,
            None,
        ))
        .await
        .unwrap()
    else {
        panic!("the competing Pause must acquire custody");
    };
    assert_eq!(
        pause.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    let row = pause.sandbox;
    let lease = row.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    let before = store.sandbox_events(&row.id, 0, 100).await.unwrap();
    assert_eq!(
        store.schedule_image_rotation(request).await.unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    let mut session = db.client().start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    for (observed, expected) in [
        (&queued, FenceCheck::StaleFence),
        (&row, FenceCheck::Superseded),
    ] {
        assert_eq!(
            store
                .guarded_recovery_replacement(
                    &mut session,
                    observed,
                    doc! {"revision": i64::try_from(queued.revision).unwrap()},
                    vec![doc! {"$set": {"revision": 0_i64}}],
                )
                .await
                .unwrap(),
            expected,
        );
    }
    session.abort_transaction().await.unwrap();
    let (candidate, orphan) = reconciler(store.clone(), DispatchRouting::fixture(), false).await;
    candidate
        .reconcile_runtime_update(&row.id, now())
        .await
        .unwrap();
    assert_eq!(store.sandbox_events(&row.id, 0, 100).await.unwrap(), before);
    assert_eq!(store.get_sandbox(&row.id).await.unwrap(), Some(row));
    assert!(super::fixtures::mongo::contains_runtime(&candidate, &orphan).await);
    db.drop().await.unwrap();
}

pub(in crate::sandbox::reconciliation::sweep) async fn mongo_release_drift() {
    use super::fixtures::mongo::{reconciler, traced_mongo};
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::store::released_runtimes::test_support::ControlledSource;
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
    let target_image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let store = Arc::new(store.with_managed_runtime_version(target_image.clone()));
    store.install_sandbox_admission_routing_fixture().unwrap();
    let unrelated = retained(0, true);
    let mut manual = retained(1, false);
    let home = manual.lifecycle.home.as_ref().unwrap();
    let native = home.native_pool.as_ref().unwrap();
    let source_runtime = manual.runtime.as_mut().unwrap();
    source_runtime.boot_id = Some("b".repeat(32));
    source_runtime
        .runtime_version
        .clone_from(&native.request.pool.spec.image.uri);
    for row in [&unrelated, &manual] {
        store.create_sandbox(row.clone()).await.unwrap();
    }
    let revision = manual.revision;
    manual
        .request_runtime_update(target_image.clone(), false, rfc3339_at(now()))
        .unwrap();
    store.save_sandbox(revision, manual.clone()).await.unwrap();
    let (candidate, orphan) = reconciler(store.clone(), DispatchRouting::fixture(), false).await;
    let spend = Arc::new(Spend(AtomicBool::new(true)));
    let candidate = candidate.with_platform_spend(spend.clone());
    let run = |id| Sweep {
        phase: Phase::ManualUpdate,
        maintenance: cma_sandbox_ops::reconciliation_maintenance::MaintenanceProgress::from_candidates(VecDeque::from([id]), false),
        ..Sweep::default()
    };
    let (_signal, shutdown) = tokio::sync::watch::channel(false);
    for row in [&manual, &unrelated] {
        let mut sweep = run(row.id.clone());
        sweep
            .step(&candidate, now(), None, None, &shutdown)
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
            .step(&candidate, later, None, None, &shutdown)
            .await
            .unwrap();
    }
    assert_eq!(
        store.get_sandbox(&unrelated.id).await.unwrap(),
        Some(unrelated)
    );
    let resumed = store.get_sandbox(&manual.id).await.unwrap().unwrap();
    assert_eq!(
        resumed.admitted_runtime_update_target(),
        Some(target_image.as_str())
    );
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

/// Op 7 committed Active and the process stopped before Op 8 was admitted.
/// The reconciler defers while admitted Agent work is unsettled, then admits
/// the retained target under Op 7's request and wakes the dispatcher.
pub(in crate::sandbox::reconciliation::sweep) async fn mongo_followup_recovery() {
    use super::fixtures::mongo::{reconciler, traced_mongo};
    use crate::agent_manager::shard_router::DispatchRouting;
    use layer2_core::sandbox::store::{AgentStore, SandboxEventStore};
    use layer2_core::sandbox::AgentStatus;

    async fn woken(wake: &tokio::sync::Notify) -> bool {
        tokio::time::timeout(Duration::from_millis(200), wake.notified())
            .await
            .is_ok()
    }

    let target = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let (db, store, _) = traced_mongo().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let store = Arc::new(store);
    let (paused, reviving, revive) = store.seed_paused_image_update_fixture(target).await;
    let active = store
        .publish_original_image_without_followup_fixture(&revive, &reviving)
        .await;
    let id = active.id.clone();
    let shard = layer2_core::sandbox_shard_id(id.as_str());
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.pending_followup_update(), Some(target));
    assert!(active.in_flight_operation().is_none());
    assert_eq!(active.operation_lease(), Some(&revive.lease));
    let working = store.seed_working_followup_agent(&active).await;
    let (candidate, orphan) = reconciler(store.clone(), DispatchRouting::fixture(), false).await;
    let _ = woken(&store.sandbox_admitted).await;

    // Unsettled Agent work defers Op 8 without changing anything.
    let events = store.sandbox_events(&id, 0, 100).await.unwrap();
    assert!(candidate
        .reconcile_runtime_update(&id, now())
        .await
        .unwrap());
    assert_eq!(
        store.get_sandbox(&id).await.unwrap().as_ref(),
        Some(&active)
    );
    assert_eq!(
        store.get_agent(&working.id).await.unwrap().as_ref(),
        Some(&working)
    );
    assert_eq!(store.sandbox_events(&id, 0, 100).await.unwrap(), events);
    assert!(!woken(&store.sandbox_admitted).await);

    // Once the turn settles the next pass admits Op 8 and wakes dispatch.
    let settled = store.settle_followup_agent_fixture(&working).await;
    assert!(candidate
        .reconcile_runtime_update(&id, now())
        .await
        .unwrap());
    assert!(woken(&store.sandbox_admitted).await);
    let update = store
        .read_admitted_sandbox_operation(&id, shard)
        .await
        .unwrap()
        .expect("the reconciler must admit the retained target");
    assert_eq!(update.lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(update.lease.phase, OpExecPhase::Executing);
    assert_eq!(update.lease.owner_member, "fixture-member");
    assert_ne!(update.lease.op_id, revive.lease.op_id);
    assert_eq!(update.lease.op_fence, revive.lease.op_fence + 1);
    let (rotating, pinned) = store
        .read_image_update_target(&update)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(rotating.in_flight_operation(), Some(&update.lease));
    assert_eq!(rotating.pending_followup_update(), None);
    assert_eq!(rotating.lifecycle.home, paused.lifecycle.home);
    assert_eq!(
        rotating.lifecycle.rollback_image.as_deref(),
        Some(
            paused
                .retained_runtime_binding()
                .unwrap()
                .runtime_version
                .as_str()
        )
    );
    assert_eq!(pinned.target_image, target);
    assert_eq!(Some(&pinned.original), active.runtime.as_ref());
    assert_eq!(pinned.generation, revive.runtime_generation + 1);
    // The idle cohort is parked under Op 8 with its own next Agent fence.
    let parked = store.get_agent(&settled.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert_eq!(parked.revision, settled.revision + 1);
    let child = parked.operation_lease().unwrap();
    assert_eq!(child.op_id, update.lease.op_id);
    assert_eq!(child.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(child.phase, OpExecPhase::Executing);
    assert_eq!(
        child.op_fence,
        settled.operation_lease().map_or(0, |prior| prior.op_fence) + 1
    );

    // A repeated pass after admission is a no-op.
    candidate
        .reconcile_runtime_update(&id, now())
        .await
        .unwrap();
    assert_eq!(store.get_sandbox(&id).await.unwrap(), Some(rotating));
    assert!(!woken(&store.sandbox_admitted).await);
    assert!(super::fixtures::mongo::contains_runtime(&candidate, &orphan).await);
    db.drop().await.unwrap();
}

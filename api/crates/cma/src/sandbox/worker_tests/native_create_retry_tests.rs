use super::*;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    RuntimeBinding,
};
use layer3_adapter::agent_sandbox::NativeClaimGuardReason;

#[path = "native_create_retry_provenance_tests.rs"]
mod provenance;

fn cold_worker(h: &Harness, pools: Arc<Pools>, enabled: bool) -> Arc<SandboxWorker> {
    let adapter = Arc::new(
        CodexAdapter::with_backend(
            Backend {
                pools: pools.clone(),
                backend: h.backend.clone(),
            },
            CodexSandboxSpec::default(),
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
        h.worker_dependencies(h.store.clone(), adapter, h.credentials.clone()),
        SandboxWorkerConfig::new("native-test", "test", runtime_image(), h.policy.clone())
            .with_home_policy(Some(policy))
            .with_native_create_retry(enabled),
    )
}

fn pending_deadline() -> AdapterError {
    AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending)
}

#[tokio::test(start_paused = true)]
async fn native_create_retry_cannot_overwrite_retirement_or_successor_authority_during_wait() {
    use crate::sandbox::home_native::{next, INITIAL_CREATE_ASSIGNMENT};

    for retiring in [false, true] {
        let h = Harness::new(vec![], 0, Duration::from_secs(60)).await;
        let created = h.create().await;
        let pools = pools(&h, &[]);
        let (adapter, mut parent) = pending_assignment(&h, &created, pools.clone()).await;
        let worker = cold_worker(&h, pools.clone(), true);
        let now = start_time(&created);
        let store = h.store.clone();
        let job = tokio::spawn(async move {
            let error = INITIAL_CREATE_ASSIGNMENT
                .scope(
                    true,
                    next(&adapter, parent.lifecycle.home.as_deref().unwrap()),
                )
                .await
                .unwrap_err();
            assert!(matches!(
                error,
                AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending)
            ));
            let delay = worker.native_retry_delay_for_test(&parent, error);
            assert_eq!(delay, Duration::from_secs(1));
            let lease = parent.work.lease.clone().unwrap();
            parent
                .work
                .retry(&lease.holder, lease.fence, rfc3339_at(now + delay))
                .unwrap();
            parent.revision += 1;
            store.save_sandbox(parent.revision - 1, parent).await
        });
        tokio::time::timeout(Duration::from_secs(1), pools.observed.notified())
            .await
            .expect("the pending Claim must be observed before changing ownership");
        if retiring {
            h.service
                .delete(
                    &caller("owner", [Capability::DeleteOwnSandbox]),
                    &created.id,
                )
                .await
                .unwrap();
        } else {
            let current = h.stored(&created.id).await;
            h.store
                .claim_sandbox_work(
                    &created.id,
                    "successor",
                    current.work.lease.unwrap().expires_at,
                    rfc3339_at(now + Duration::from_secs(7200)),
                )
                .await
                .unwrap()
                .unwrap();
        }
        let changed = h.stored(&created.id).await;
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(6), job)
                .await
                .unwrap()
                .unwrap(),
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(h.stored(&created.id).await, changed);
        assert_eq!(call_count(&pools, "claim"), 1);
        assert_eq!(call_count(&pools, "adopt"), 0);
        assert_eq!(call_count(&pools, "reclaim"), 0);
    }
}

#[path = "native_create_retry_mongo_fixture.rs"]
mod mongo;
use mongo::{due_successor, reopen_cold_store, retry_due_at};

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_create_retry_observes_fourteen_second_cold_assignment_on_original_claim() {
    use super::super::cadence::{
        drive_observations, hold_observation_clock, with_observation_clock,
    };

    let _clock = hold_observation_clock();
    for fast in [false, true] {
        let mut fixture = ColdFixture::open(vec![], None).await;
        let pools = pools_with_store(Arc::new(fixture.mongo.store.clone()), &[]);
        let mut ctx = fixture.context.clone();
        let origin = ctx.lease.clone();
        let mut pending_home: Option<SandboxHome> = None;
        let mut started_ms = 0_u64;

        let assigned_ms = loop {
            reopen_cold_store(&mut fixture).await;
            let worker =
                mongo_native_worker(&fixture, pools.clone(), &ctx.lease.owner_member, fast);
            let ready_in = 14_000_u64.saturating_sub(started_ms);
            pools.pending_claim.store(ready_in > 0, Ordering::SeqCst);
            let (outcome, server_ms, elapsed_ms) = with_observation_clock(async {
                let tick = Instant::now();
                let store = &fixture.mongo.store;
                let phases = store.sandbox_phases("provisioning");
                let server_ms = phases.server_time_ms().await.unwrap();
                let clock = || server_ms + i64::try_from(tick.elapsed().as_millis()).unwrap();
                let guard = FencedTimeoutGuard::new(&phases, &clock);
                let (outcome, ()) = tokio::join!(
                    guard.run::<_, QuiescenceProof>(
                        &ctx,
                        fixture.execute_b2(&worker, store, &ctx),
                        async |_| panic!("the original Claim must be observed within its deadline"),
                        async |receipt| store
                            .commit_cold_create(
                                &ctx,
                                &fixture.custody,
                                receipt,
                                &layer2_core::now_rfc3339()
                            )
                            .await,
                        async |_, _| panic!("the original Claim must not be rolled back"),
                    ),
                    drive_observations(&pools, (ready_in > 0).then_some(ready_in), 0, 5_000, fast),
                );
                (
                    outcome.unwrap(),
                    server_ms,
                    u64::try_from(tick.elapsed().as_millis()).unwrap(),
                )
            })
            .await;
            let stored = fixture.read().await;
            let home = stored.lifecycle.home.as_deref().unwrap();
            let native = home.native_pool.as_ref().unwrap();
            let claim = native.claim.as_ref().unwrap();
            assert!(native.cleanup.is_none() && !native.cleaned && !home.released);
            assert_eq!(claim.uid, "claim-uid");
            assert_eq!(ctx.lease.op_id, origin.op_id);
            assert_eq!(ctx.lease.originating_fence(), origin.op_fence);

            if outcome == Outcome::Published {
                assert_eq!(stored.status, SandboxStatus::Active);
                assert_eq!(claim.sandbox_name.as_deref(), Some("warm-member"));
                let receipt = home.receipt.as_ref().unwrap();
                assert_eq!(receipt.storage_generation, "pvc-uid");
                let authority = receipt.native_authority.as_ref().unwrap();
                assert_eq!(authority.claim, *claim);
                assert_eq!(authority.sandbox_uid, "member-uid");
                assert_eq!(authority.pvc_uid, "pvc-uid");
                let original = pending_home.unwrap();
                assert_eq!(
                    &claim.request,
                    &original
                        .native_pool
                        .as_ref()
                        .unwrap()
                        .claim
                        .as_ref()
                        .unwrap()
                        .request
                );
                break started_ms + elapsed_ms;
            }

            assert_eq!(outcome, Outcome::RetryScheduled);
            assert_eq!(stored.status, SandboxStatus::Provisioning);
            assert!(stored.runtime.is_none() && home.receipt.is_none());
            if let Some(previous) = &pending_home {
                assert_eq!(home, previous);
            }
            pending_home = Some(home.clone());
            let ready_at = retry_due_at(&fixture, &ctx).await;
            let delay = if fast { 6_000 } else { 30_000 };
            assert_eq!(ready_at, server_ms + delay);
            started_ms += u64::try_from(delay).unwrap();
            assert!(ctx.attempt < 5, "cold preparation did not finish");
            ctx = due_successor(&fixture, &ctx, ctx.attempt + 1, fast).await;
        };
        if fast {
            assert!((14_000..=14_250).contains(&assigned_ms));
        } else {
            assert_eq!(assigned_ms, 30_000);
        }
        println!("Original Claim assignment: short retry={fast}, {assigned_ms} ms");
        for operation in ["claim", "select", "adopt"] {
            assert_eq!(call_count(&pools, operation), 1);
        }
        assert_eq!(call_count(&pools, "remove"), 0);
        assert_eq!(call_count(&pools, "reclaim"), 0);
        fixture.mongo.drop_database().await;
    }
}

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_create_retry_budget_survives_worker_replacement_without_resetting_attempts() {
    use super::super::cadence::{
        drive_observations, hold_observation_clock, with_observation_clock,
    };

    let _clock = hold_observation_clock();
    let mut fixture = ColdFixture::open(vec![], None).await;
    fixture.accept_managed_key().await;
    let pools = pools_with_store(Arc::new(fixture.mongo.store.clone()), &[]);
    pools.pending_claim.store(true, Ordering::SeqCst);
    let mut ctx = fixture.context.clone();
    let mut original = None;
    for attempt in 0..7 {
        reopen_cold_store(&mut fixture).await;
        let worker = mongo_native_worker(&fixture, pools.clone(), &ctx.lease.owner_member, true);
        let start_ms = with_observation_clock(async {
            let began = Instant::now();
            let (start_ms, ()) = tokio::join!(
                schedule_pending_create(&fixture, &worker, &ctx),
                drive_observations(&pools, None, 0, 5_000, attempt < 5),
            );
            assert_eq!(began.elapsed(), Duration::from_secs(5));
            start_ms
        })
        .await;
        let stored = fixture.read().await;
        assert_eq!(stored.status, SandboxStatus::Provisioning);
        let row = fixture
            .mongo
            .rows
            .find_one(doc! {"_id": ctx.resource_id()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_i64("op_attempt").unwrap(), i64::from(attempt + 1));
        if let Some(home) = &original {
            assert_eq!(&stored.lifecycle.home, home);
        } else {
            original = Some(stored.lifecycle.home);
        }
        assert_eq!(
            retry_due_at(&fixture, &ctx).await,
            start_ms + if attempt < 5 { 6_000 } else { 30_000 },
        );
        if attempt < 6 {
            ctx = due_successor(&fixture, &ctx, attempt + 1, true).await;
        }
    }
    assert_eq!(call_count(&pools, "claim"), 1);
    assert_eq!(call_count(&pools, "adopt"), 0);
    fixture.mongo.drop_database().await;
}

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_create_retry_excludes_crashes_credentials_retirement_and_recovery() {
    use super::super::cadence::{
        drive_observations, hold_observation_clock, with_observation_clock,
    };

    let _clock = hold_observation_clock();
    let fixture = ColdFixture::open(vec![], None).await;
    let pools = pools_with_store(Arc::new(fixture.mongo.store.clone()), &[]);
    pools.pending_claim.store(true, Ordering::SeqCst);
    let worker = mongo_native_worker(
        &fixture,
        pools.clone(),
        &fixture.context.lease.owner_member,
        true,
    );
    with_observation_clock(async {
        tokio::join!(
            schedule_pending_create(&fixture, &worker, &fixture.context),
            drive_observations(&pools, None, 0, 5_000, true),
        );
    })
    .await;
    let original = fixture.read().await;
    let rows = &fixture.mongo.rows;
    let filter = doc! {"_id": fixture.context.resource_id()};
    let durable = rows.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(
        worker.native_retry_delay_for_test(&original, pending_deadline()),
        Duration::from_secs(1)
    );
    for error in [
        AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Unschedulable),
        AdapterError::NativeClaimNotReady(NativeClaimGuardReason::CrashLoop),
        AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Restarting),
        AdapterError::Unavailable("transport failure".into()),
        AdapterError::Rejected("claim UID changed".into()),
    ] {
        assert_eq!(
            worker.native_retry_delay_for_test(&original, error),
            Duration::from_secs(30)
        );
    }
    let authority = layer2_core::sandbox::SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "fixture".into(),
        provider_state_version: 1,
        issued_at: original.created_at.clone(),
        expires_at: String::new(),
        grant_fingerprint: "a".repeat(64),
    };
    for case in [
        "no_home",
        "no_claim",
        "cleaning",
        "cleaned",
        "released",
        "intent",
        "pending",
        "current",
        "delivered",
        "retained",
        "retiring",
        "active",
        "bound",
        "lifecycle",
        "budget",
    ] {
        let mut candidate = original.clone();
        match case {
            "no_home" => candidate.lifecycle.home = None,
            "no_claim" => {
                candidate
                    .lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .native_pool
                    .as_mut()
                    .unwrap()
                    .claim = None
            }
            "cleaning" => {
                let native = candidate
                    .lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .native_pool
                    .as_mut()
                    .unwrap();
                native.cleanup = Some(NativePoolCleanup {
                    request: native.request.clone(),
                    claim: native.claim.clone(),
                    members: vec![],
                });
            }
            "cleaned" => {
                candidate
                    .lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .native_pool
                    .as_mut()
                    .unwrap()
                    .cleaned = true
            }
            "released" => candidate.lifecycle.home.as_mut().unwrap().released = true,
            "intent" => candidate.credential.key_generation = 1,
            "pending" => candidate.credential.pending = Some(authority.clone()),
            "current" => candidate.credential.current = Some(authority.clone()),
            "delivered" => candidate.credential.delivered = true,
            "retained" => candidate.lifecycle.runtime_generation_high_water = 2,
            "retiring" => candidate.status = SandboxStatus::Retiring,
            "active" => candidate.status = SandboxStatus::Active,
            "bound" => {
                candidate.runtime = Some(RuntimeBinding {
                    boot_id: Some("a".repeat(32)),
                    runtime_id: "bound-fixture-runtime".into(),
                    runtime_version: runtime_image(),
                    provision_generation: Some(1),
                    bound_at: candidate.updated_at.clone(),
                });
            }
            "lifecycle" => candidate.hydrate_operation_lease(Some(
                ActiveOpLease::successor(
                    original.operation_lease(),
                    "fixture-revive".into(),
                    MajorOpKind::ReviveSandbox,
                    "native-test".into(),
                    0,
                )
                .unwrap(),
            )),
            "budget" => candidate.work.attempts = 5,
            _ => unreachable!(),
        }
        assert_eq!(
            worker.native_retry_delay_for_test(&candidate, pending_deadline()),
            Duration::from_secs(30),
            "{case}"
        );
    }
    assert_eq!(fixture.read().await, original);
    assert_eq!(rows.find_one(filter).await.unwrap(), Some(durable));
    assert_eq!(call_count(&pools, "claim"), 1);
    assert_eq!(call_count(&pools, "adopt"), 0);
    fixture.mongo.drop_database().await;
}

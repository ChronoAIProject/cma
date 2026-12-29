//! Tests for failpoint selection and for pausing a leased reconcile before its provider write.
use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus};

use super::super::failpoints::{candidate_selector, lane_selector};
use super::fakes::target;

#[test]
fn selectors_name_the_lane_and_only_a_staged_candidate() {
    assert_eq!(lane_selector(WarmPoolLane::Agent), "lane:agent");
    assert_eq!(lane_selector(WarmPoolLane::Machine), "lane:machine");
    let staged = target(
        WarmPoolLane::Machine,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Preparing,
        1,
        1,
    );
    assert_eq!(
        candidate_selector(&staged).as_deref(),
        Some("candidate:machine")
    );
    for (mode, status) in [
        (WarmPoolMode::LaneDefault, WarmPoolStatus::Active),
        (WarmPoolMode::OperatorCustom, WarmPoolStatus::Preparing),
        (WarmPoolMode::OnDemandCold, WarmPoolStatus::Preparing),
    ] {
        let other = target(WarmPoolLane::Agent, mode, status, 1, 0);
        assert_eq!(candidate_selector(&other), None, "{mode:?} {status}");
    }
}

#[cfg(feature = "qualification-hooks")]
#[tokio::test]
async fn fp5_holds_a_leased_reconcile_before_its_provider_write() {
    use std::sync::Arc;
    use std::time::Duration;

    use cma_qualification::failpoint::WarmPoolPoint;
    use tokio::time::Instant;

    use super::super::reconciler::PoolStep;
    use super::fakes::{Harness, MEMBER};
    use super::NOW;

    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        31,
        2,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    let arm = cma_qualification::warm_pool::global()
        .arm(
            WarmPoolPoint::ReconcileBeforeProviderWrite,
            &pool_id,
            Duration::from_secs(5),
            None,
        )
        .unwrap();
    let reconciler = Arc::new(harness.reconciler());
    let record = harness.store.target(&pool_id);
    let work = tokio::spawn({
        let reconciler = reconciler.clone();
        async move { reconciler.reconcile(&record, &[], MEMBER, NOW).await }
    });

    let arrival = arm
        .reached(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    let lease = harness.store.target(&pool_id).target.op_lease.unwrap();
    assert_eq!(arrival.op_fence, Some(lease.op_fence));
    assert_eq!(arrival.op_id.as_deref(), Some(lease.op_id.as_str()));
    assert_eq!(arrival.pool_id.as_deref(), Some(pool_id.as_str()));
    assert_eq!(harness.control.state().reconciles, 0);
    arm.release();
    assert_eq!(work.await.unwrap().unwrap(), PoolStep::Converged);
    assert_eq!(harness.control.state().reconciles, 1);
}

/// A second member, its clock past the held lease, drains the pool to zero
/// and removes it and its template through the normal reconciler until the
/// target is Retired.
#[cfg(feature = "qualification-hooks")]
async fn retire_as_second_member(harness: &super::fakes::Harness, pool_id: &str, later: i64) {
    use super::super::ports::{PoolStore, PoolTransition};
    use super::super::reconciler::PoolStep;

    let draining = harness
        .store
        .transition_pool(&PoolTransition {
            expected_selected: None,
            pool_id,
            expected_revision: harness.store.target(pool_id).revision,
            from: WarmPoolStatus::Active,
            to: WarmPoolStatus::Draining,
            expected_op_fence: None,
            retire_eligible_after_ms: None,
            now_ms: later,
        })
        .await
        .unwrap();
    assert!(draining);
    let reconciler = harness.reconciler();
    for _ in 0..8 {
        let record = harness.store.target(pool_id);
        let step = reconciler.reconcile(&record, &[], "cma-1", later).await;
        if step.unwrap() == PoolStep::Retired {
            return;
        }
    }
    panic!("the second member did not retire {pool_id}");
}

/// FP5 holds a leased resize while a second member
/// retires the pool and both provider objects are removed. Released, the held
/// attempt dispatches nothing to the provider and writes nothing durable.
#[cfg(feature = "qualification-hooks")]
#[tokio::test]
async fn fp5_released_after_retirement_never_dispatches_a_provider_create() {
    use std::sync::Arc;
    use std::time::Duration;

    use cma_qualification::failpoint::WarmPoolPoint;
    use tokio::time::Instant;

    use super::super::failpoints::fp5;
    use super::super::reconciler::PoolStep;
    use super::fakes::{Harness, MEMBER};
    use super::NOW;

    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        47,
        10,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    harness.control.provide(&pool_id, 1, 1);
    let arm = cma_qualification::warm_pool::global()
        .arm(
            WarmPoolPoint::ReconcileBeforeProviderWrite,
            &pool_id,
            Duration::from_secs(5),
            None,
        )
        .unwrap();
    let reconciler = Arc::new(harness.reconciler());
    let record = harness.store.target(&pool_id);
    let work = tokio::spawn({
        let reconciler = reconciler.clone();
        async move { reconciler.reconcile(&record, &[], MEMBER, NOW).await }
    });
    let arrival = arm
        .reached(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    let held = harness.store.target(&pool_id).target.op_lease.unwrap();
    assert_eq!(arrival.op_fence, Some(held.op_fence));
    assert_eq!(arrival.op_id.as_deref(), Some(held.op_id.as_str()));
    // FP5 captured exactly the lease it held.
    let captured = fp5::captured(&pool_id, &held.op_id, held.op_fence).unwrap();
    assert_eq!(captured.lease, held);

    retire_as_second_member(&harness, &pool_id, NOW + 10_000).await;
    let tombstone = harness.store.target(&pool_id);
    assert_eq!(tombstone.target.status, WarmPoolStatus::Retired);
    assert!(tombstone.last_op_fence > held.op_fence);
    assert_eq!(tombstone.target.op_lease, None);
    let calls = harness.control.state().reconciles;
    let (records, writes) = {
        let store = harness.store.state();
        (store.record_reconciles, store.writes)
    };
    assert!(!harness.control.state().pools.contains_key(&pool_id));
    assert!(!harness.control.state().templates.contains(&pool_id));

    arm.release();
    assert_eq!(work.await.unwrap().unwrap(), PoolStep::Superseded);
    let provider = harness.control.state();
    assert_eq!(provider.reconciles, calls);
    assert!(!provider.pools.contains_key(&pool_id));
    assert!(!provider.templates.contains(&pool_id));
    drop(provider);
    assert_eq!(harness.store.target(&pool_id), tombstone);
    let store = harness.store.state();
    assert_eq!((store.record_reconciles, store.writes), (records, writes));
}

/// After refusal of the held resize, `record-reconcile-stale` binds
/// to its released FP5 arm and drives the ordinary record write once. The
/// store answers false at its lease check and the tombstone stays identical.
/// Any authority it cannot confirm refuses before a store call.
#[cfg(feature = "qualification-hooks")]
#[tokio::test]
async fn fp5_store_probe_returns_false_and_preserves_retired_tombstone() {
    use std::sync::Arc;

    use super::super::qual_ctl::stale::{StaleRecordStore, TargetBytes};
    use super::super::qual_ctl::Control;
    use super::super::reconciler::PoolStep;
    use super::fake_store::FakeStore;
    use super::fakes::{Harness, MEMBER};
    use super::NOW;

    /// The fake record's full rendering stands in for its stored bytes.
    struct RenderedBytes(Arc<FakeStore>);

    #[async_trait::async_trait]
    impl TargetBytes for RenderedBytes {
        async fn target_bytes(&self, pool_id: &str) -> Result<Option<Vec<u8>>, String> {
            let state = self.0.state();
            Ok(state
                .targets
                .get(pool_id)
                .map(|record| format!("{record:?}").into_bytes()))
        }
    }

    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        49,
        10,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    harness.control.provide(&pool_id, 1, 1);
    let control = Control::new(
        cma_qualification::warm_pool::global(),
        "am-0".into(),
        None,
        "incarnation-0".into(),
    )
    .with_stale_store(StaleRecordStore {
        store: harness.store.clone(),
        bytes: Arc::new(RenderedBytes(harness.store.clone())),
    });
    let line = format!("arm wp.reconcile.before_provider_write {pool_id} --arm-id fp5-stale");
    assert_eq!(control.handle(&line).await["arm_id"], "fp5-stale");
    let reconciler = Arc::new(harness.reconciler());
    let record = harness.store.target(&pool_id);
    let work = tokio::spawn({
        let reconciler = reconciler.clone();
        async move { reconciler.reconcile(&record, &[], MEMBER, NOW).await }
    });
    let waited = control.handle("wait fp5-stale 5").await;
    assert_eq!(waited["reached"], true);
    let op_fence = waited["op_fence"].as_u64().unwrap();
    // A held arm is not yet bound: only a released one is.
    let probe = "record-reconcile-stale fp5-stale";
    assert!(control.handle(probe).await["error"].is_string());

    retire_as_second_member(&harness, &pool_id, NOW + 10_000).await;
    let tombstone = harness.store.target(&pool_id);
    let released = control.handle("release fp5-stale").await;
    assert_eq!(released["released"], true);
    assert_eq!(work.await.unwrap().unwrap(), PoolStep::Superseded);
    let calls = harness.store.state().record_reconciles;

    // Unconfirmed authority refuses before any store call.
    let refuses = |mutate: fn(&mut super::super::ports::PoolTargetRecord, u64)| {
        let mut altered = tombstone.clone();
        mutate(&mut altered, op_fence);
        altered
    };
    let current_lease = harness.store.state().last_leases[&pool_id].clone();
    let mut leased = tombstone.clone();
    leased.target.op_lease = Some(current_lease);
    for altered in [
        leased,
        refuses(|record, _| record.target.status = WarmPoolStatus::Removing),
        refuses(|record, fence| record.last_op_fence = fence),
    ] {
        harness.store.insert(altered);
        assert!(control.handle(probe).await["error"].is_string());
    }
    harness.store.insert(tombstone.clone());
    let unknown = control.handle("record-reconcile-stale another-arm").await;
    assert!(unknown["error"].is_string());
    assert_eq!(harness.store.state().record_reconciles, calls);

    let writes = harness.store.state().writes;
    let answer = control.handle(probe).await;
    assert_eq!(answer["recorded"], false);
    assert_eq!(answer["record_error"], serde_json::Value::Null);
    assert_eq!(answer["tombstone_identical"], true);
    assert_eq!(answer["tombstone_before"], answer["tombstone_after"]);
    assert_eq!(answer["held_fence"], op_fence);
    assert_eq!(answer["op_fence"], op_fence);
    assert_eq!(answer["op_id"], waited["op_id"]);
    assert_eq!(answer["hold_id"], released["hold_id"]);
    assert_eq!(answer["lease"]["op_fence"], op_fence);
    assert_eq!(answer["current_status"], "retired");
    assert_eq!(answer["current_last_op_fence"], tombstone.last_op_fence);
    let store = harness.store.state();
    assert_eq!(store.record_reconciles, calls + 1);
    assert_eq!(store.writes, writes);
    drop(store);
    assert_eq!(harness.store.target(&pool_id), tombstone);

    // A released arm answers one invocation.
    assert!(control.handle(probe).await["error"].is_string());
    assert_eq!(harness.store.state().record_reconciles, calls + 1);
}

/// Live 8.3-4 regression on a single owning member: FP5 holds candidate `C1`
/// rev 1 before `admit_mutation` while `ReconcileScheduler::run` still
/// converges another pool `C2`, advances superseded `C1` through
/// `Draining -> Removing -> Retired`, and rejects rev 1 with zero provider
/// writes once FP5 releases.
#[cfg(feature = "qualification-hooks")]
#[tokio::test]
async fn fp5_held_on_scheduler_does_not_block_other_targets_or_same_pool_retirement() {
    use std::sync::Arc;
    use std::time::Duration;

    use cma_qualification::failpoint::WarmPoolPoint;
    use layer2_core::warm_pool::LaneCandidateRelease;
    use tokio::sync::{watch, Notify};
    use tokio::time::Instant;

    use super::super::ports::{now_ms, CandidateStage, PoolControl, PoolStore, PoolWake};
    use super::super::reconciler::PoolTargetReconciler;
    use super::super::scheduler::ReconcileScheduler;
    use super::fakes::{configuration, image, isolation, spec, Harness, MEMBER};

    struct NotifyWake(Arc<Notify>);

    impl PoolWake for NotifyWake {
        fn pool_committed(&self, _pool_id: &str) {
            self.0.notify_one();
        }
        fn lane_committed(&self, _lane: WarmPoolLane) {}
        fn prepared_cutover(&self, _lane: WarmPoolLane) {}
    }

    let harness = Harness::new();
    let started_ms = now_ms();
    harness.store.seed_lane_releases(started_ms).await.unwrap();
    let cfg = configuration(spec(&image(WarmPoolLane::Agent, 57), 1000, 1024));
    let c1 = cfg.config_sha256.clone();
    let candidate =
        LaneCandidateRelease::new(c1.clone(), cfg.spec.image.uri.clone(), 1, started_ms).unwrap();
    assert!(harness
        .store
        .stage_lane_candidate(&CandidateStage {
            lane: WarmPoolLane::Agent,
            expected_release_seq: 0,
            candidate: &candidate,
            configuration: &cfg,
            isolation_profile_sha256: &isolation(),
            target_replicas: 1,
            owner_member: MEMBER,
            now_ms: started_ms,
        })
        .await
        .unwrap());

    let mut c2_record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        58,
        1,
    );
    c2_record.binding = None;
    let c2 = c2_record.target.pool_id.clone();
    harness.store.insert(c2_record);

    let arm = cma_qualification::warm_pool::global()
        .arm(
            WarmPoolPoint::ReconcileBeforeProviderWrite,
            &c1,
            Duration::from_secs(10),
            None,
        )
        .unwrap();

    let pool_wake = Arc::new(Notify::new());
    let reconciler = Arc::new(PoolTargetReconciler::new(
        harness.store.clone(),
        harness.control.clone(),
        Arc::new(NotifyWake(pool_wake.clone())),
    ));
    let scheduler = Arc::new(ReconcileScheduler::new(
        harness.store.clone(),
        reconciler,
        harness.shards.clone(),
    ));
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(scheduler.run(pool_wake.clone(), harness.control.changed(), stopped));

    let arrival = arm
        .reached(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(arrival.pool_id.as_deref(), Some(c1.as_str()));
    let held_fence = arrival.op_fence.unwrap();

    tokio::time::timeout(Duration::from_secs(5), async {
        while !harness
            .control
            .state()
            .pools
            .get(&c2)
            .is_some_and(|pool| pool.desired == 1)
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("C2 converged while C1 was held at FP5");

    assert!(harness
        .store
        .abort_lane_candidate(WarmPoolLane::Agent, 0, &c1, now_ms())
        .await
        .unwrap());
    pool_wake.notify_one();

    tokio::time::timeout(Duration::from_secs(5), async {
        while harness.store.target(&c1).target.status != WarmPoolStatus::Retired {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("C1 retired while FP5 still held rev 1");

    let tombstone = harness.store.target(&c1);
    assert!(tombstone.last_op_fence > held_fence);
    assert_eq!(tombstone.target.op_lease, None);
    let calls_before = harness.control.state().reconciles;
    let records_before = harness.store.state().record_reconciles;
    assert_eq!(calls_before, 1);

    arm.release();
    stop.send(true).unwrap();
    task.await.unwrap();

    let provider = harness.control.state();
    assert_eq!(provider.reconciles, calls_before);
    assert!(!provider.pools.contains_key(&c1));
    assert!(!provider.templates.contains(&c1));
    drop(provider);
    assert_eq!(harness.store.target(&c1), tombstone);
    assert_eq!(harness.store.state().record_reconciles, records_before);
    assert!(harness.store.state().permits.is_empty());
}

#[cfg(feature = "qualification-hooks")]
#[tokio::test]
async fn fp6_refreshes_now_ms_after_hold_and_survivor_takeover_fences_original() {
    use std::sync::Arc;
    use std::time::Duration;

    use cma_qualification::failpoint::WarmPoolPoint;
    use layer2_core::warm_pool::{PoolOpLease, DEFAULT_SUPERSEDED_COOLDOWN_MS};
    use tokio::time::Instant;

    use super::super::ports::{now_ms, PoolStore};
    use super::super::release_controller::LaneStep;
    use super::fakes::{image, target, Harness, MEMBER};

    // Part 1: FP6 hold refreshes `now_ms` after release instead of backdating to pass entry.
    let harness = Harness::new();
    let lane = WarmPoolLane::Agent;
    let started_ms = now_ms();
    harness.store.seed_lane_releases(started_ms).await.unwrap();
    let old_record = target(
        lane,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        61,
        1,
    );
    let old_pool_id = old_record.target.pool_id.clone();
    harness.control.provide(&old_pool_id, 1, 1);
    harness.store.insert(old_record);
    let mut seed_lane = harness.store.lane(lane);
    seed_lane.release_seq = 1;
    seed_lane.active_image = Some(image(lane, 61));
    seed_lane.active_default_pool_id = Some(old_pool_id.clone());
    harness.store.set_lane(seed_lane);

    let desired = harness.source.release(lane, 62, 1);
    let controller = Arc::new(harness.lanes());
    controller
        .evaluate(&harness.store.lane(lane), MEMBER, started_ms)
        .await
        .unwrap();
    harness.control.provide(&desired.pool_id, 1, 1);
    let staged_lane = harness.store.lane(lane);
    let staged_fence = staged_lane.op_lease.as_ref().unwrap().op_fence;

    let arm = cma_qualification::warm_pool::global()
        .arm(
            WarmPoolPoint::LaneBeforePromote,
            "lane:agent",
            Duration::from_secs(5),
            None,
        )
        .unwrap();
    let work = tokio::spawn({
        let controller = controller.clone();
        let lane_snapshot = staged_lane.clone();
        async move {
            controller
                .evaluate(&lane_snapshot, MEMBER, started_ms)
                .await
        }
    });
    let arrival = arm
        .reached(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(arrival.op_fence, Some(staged_fence));

    tokio::time::sleep(Duration::from_millis(25)).await;
    let released_at_ms = now_ms();
    arm.release();
    let step = work.await.unwrap().unwrap();
    assert_eq!(
        step,
        LaneStep::Promoted {
            pool_id: desired.pool_id.clone(),
            superseded_pool_id: Some(old_pool_id.clone()),
        }
    );
    let promoted_lease = harness.store.lane(lane).op_lease.unwrap();
    let lease_ms = i64::try_from(PoolOpLease::LEASE_DURATION.as_millis()).unwrap();
    assert_eq!(promoted_lease.op_fence, staged_fence + 1);
    assert!(
        promoted_lease.lease_until_ms >= released_at_ms + lease_ms - 5,
        "lease_until_ms {} should reflect post-FP6 release time {}",
        promoted_lease.lease_until_ms,
        released_at_ms + lease_ms
    );
    let superseded_after = harness
        .store
        .target(&old_pool_id)
        .target
        .retire_eligible_after_ms
        .unwrap();
    assert!(superseded_after >= released_at_ms + DEFAULT_SUPERSEDED_COOLDOWN_MS - 5);

    // Part 2: Surviving replica takes over while original holder is held at FP6.
    let desired_next = harness.source.release(lane, 63, 1);
    let stage2_ms = now_ms();
    controller
        .evaluate(&harness.store.lane(lane), MEMBER, stage2_ms)
        .await
        .unwrap();
    harness.control.provide(&desired_next.pool_id, 1, 1);
    let staged2 = harness.store.lane(lane);
    let fence2 = staged2.op_lease.as_ref().unwrap().op_fence;

    let arm2 = cma_qualification::warm_pool::global()
        .arm(
            WarmPoolPoint::LaneBeforePromote,
            "lane:agent",
            Duration::from_secs(5),
            None,
        )
        .unwrap();
    let held_original = tokio::spawn({
        let controller = controller.clone();
        let snapshot = staged2.clone();
        async move { controller.evaluate(&snapshot, MEMBER, stage2_ms).await }
    });
    arm2.reached(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();

    // Survivor replica promotes while original is stuck at FP6 (arm2 is one-shot).
    let survivor = "cma-survivor";
    let takeover_step = controller
        .evaluate(&harness.store.lane(lane), survivor, now_ms())
        .await
        .unwrap();
    assert_eq!(
        takeover_step,
        LaneStep::Promoted {
            pool_id: desired_next.pool_id.clone(),
            superseded_pool_id: Some(desired.pool_id.clone()),
        }
    );
    let takeover_lease = harness.store.lane(lane).op_lease.unwrap();
    assert_eq!(takeover_lease.owner_member, survivor);
    assert_eq!(takeover_lease.op_fence, fence2 + 1);

    // Releasing the original holder after takeover must lose without overwriting the lane.
    arm2.release();
    assert_eq!(held_original.await.unwrap().unwrap(), LaneStep::Lost);
    assert_eq!(harness.store.lane(lane).op_lease.unwrap(), takeover_lease);
}

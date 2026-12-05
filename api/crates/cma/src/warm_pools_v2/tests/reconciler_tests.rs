//! `PoolOp 3`, `PoolOp 5` and fence invariants of the pool target reconciler.
use std::sync::Arc;

use layer2_core::warm_pool::{
    PoolOpKind, WarmPoolLane, WarmPoolMode, WarmPoolStatus, DEFAULT_COLD_IDLE_TTL_MS,
};

use super::super::cold::ColdPools;
use super::super::ports::{
    PoolControl, PoolControlError, PoolReconcile, PoolStore, PoolTransition,
};
use super::super::reconciler::{PoolStep, PoolTargetReconciler};
use super::fakes::{image, spec, target, FakePlanner, Harness, Wake, MEMBER};
use super::{lane_buckets, NOW};

async fn step(
    harness: &Harness,
    reconciler: &PoolTargetReconciler,
    pool_id: &str,
    now_ms: i64,
) -> PoolStep {
    let record = harness.store.target(pool_id);
    let lanes = harness.store.lane_releases(&lane_buckets()).await.unwrap();
    reconciler
        .reconcile(&record, &lanes, MEMBER, now_ms)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_on_demand_cold_pool_serves_then_drains_after_its_idle_ttl_and_retires() {
    let harness = Harness::new();
    let cold = ColdPools::new(
        harness.store.clone(),
        harness.control.clone(),
        Arc::new(FakePlanner),
        harness.wake.clone(),
    );
    let shape = spec(&image(WarmPoolLane::Agent, 7), 2_000, 4_096);
    let record = cold
        .ensure(&shape, WarmPoolLane::Agent, MEMBER, NOW)
        .await
        .unwrap();
    let pool_id = record.target.pool_id.clone();
    assert_eq!(record.target.mode, WarmPoolMode::OnDemandCold);
    assert_eq!(record.target.status, WarmPoolStatus::Preparing);
    assert_eq!(record.target.target_replicas, 0);
    assert_eq!(record.target.idle_ttl_ms, Some(DEFAULT_COLD_IDLE_TTL_MS));
    assert_eq!(harness.wake.take(), [Wake::Pool(pool_id.clone())]);
    let reconciler = harness.reconciler();

    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::Converged
    );
    assert_eq!(harness.control.state().pools[&pool_id].desired, 0);
    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::Activated
    );
    let deadline = tokio::time::Instant::now();
    assert!(cold.await_active(&pool_id, deadline).await.unwrap());

    // A claim detached at `detached`; the pool stays until its idle TTL passes.
    let detached = NOW + 100;
    harness
        .store
        .state()
        .targets
        .get_mut(&pool_id)
        .unwrap()
        .target
        .last_detached_at_ms = detached;
    let idle = detached + DEFAULT_COLD_IDLE_TTL_MS;
    assert_eq!(
        step(&harness, &reconciler, &pool_id, idle - 1_000).await,
        PoolStep::Steady
    );
    assert_eq!(
        step(&harness, &reconciler, &pool_id, idle + 1_000).await,
        PoolStep::Draining
    );
    let draining = harness.store.target(&pool_id).target;
    assert_eq!(draining.status, WarmPoolStatus::Draining);
    assert_eq!(draining.retire_eligible_after_ms, Some(idle + 1_000));

    assert_eq!(
        step(&harness, &reconciler, &pool_id, idle + 2_000).await,
        PoolStep::Removing
    );
    assert_eq!(
        step(&harness, &reconciler, &pool_id, idle + 3_000).await,
        PoolStep::WaitingForProvider
    );
    assert_eq!(
        step(&harness, &reconciler, &pool_id, idle + 4_000).await,
        PoolStep::WaitingForProvider
    );
    assert_eq!(
        step(&harness, &reconciler, &pool_id, idle + 5_000).await,
        PoolStep::Retired
    );
    assert_eq!(
        harness.store.target(&pool_id).target.status,
        WarmPoolStatus::Retired
    );
    let control = harness.control.state();
    assert!(!control.pools.contains_key(&pool_id));
    assert!(!control.templates.contains(&pool_id));
    // One create, three removal steps, and never a scale-up or a list.
    assert_eq!((control.reconciles, control.retires), (1, 3));
}

#[tokio::test]
async fn a_draining_pool_with_claims_or_a_lane_reference_cannot_start_removal() {
    let harness = Harness::new();
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Draining,
        1,
        0,
    );
    record.target.active_claims = 1;
    record.target.retire_eligible_after_ms = Some(NOW);
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 0, 0);
    harness.store.insert(record);
    let reconciler = harness.reconciler();

    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::WaitingForClaims
    );
    // Storage refuses the edge as well (invariant I2).
    let edge = PoolTransition {
        pool_id: &pool_id,
        from: WarmPoolStatus::Draining,
        to: WarmPoolStatus::Removing,
        expected_op_fence: None,
        retire_eligible_after_ms: None,
        now_ms: NOW,
    };
    assert!(!harness.store.transition_pool(&edge).await.unwrap());

    harness
        .store
        .state()
        .targets
        .get_mut(&pool_id)
        .unwrap()
        .target
        .active_claims = 0;
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let mut lane = harness.store.lane(WarmPoolLane::Agent);
    lane.active_default_pool_id = Some(pool_id.clone());
    harness.store.set_lane(lane.clone());
    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::WaitingForClaims
    );

    lane.active_default_pool_id = None;
    harness.store.set_lane(lane);
    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::Removing
    );
}

#[tokio::test]
async fn a_superseded_default_scales_to_zero_then_waits_out_its_cooldown() {
    let harness = Harness::new();
    let eligible = NOW + 120_000;
    let mut record = target(
        WarmPoolLane::Machine,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Draining,
        1,
        0,
    );
    record.target.retire_eligible_after_ms = Some(eligible);
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 2, 2);
    harness.store.insert(record);
    let reconciler = harness.reconciler();

    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::Converged
    );
    assert_eq!(harness.control.state().pools[&pool_id].desired, 0);
    let waiting = step(&harness, &reconciler, &pool_id, NOW + 1_000).await;
    assert_eq!(waiting, PoolStep::WaitingUntil(eligible));
    assert_eq!(waiting.retry_at_ms(), Some(eligible));
    assert_eq!(
        step(&harness, &reconciler, &pool_id, eligible).await,
        PoolStep::Removing
    );
}

#[tokio::test]
async fn a_stale_fence_cannot_overwrite_a_newer_resize() {
    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OperatorCustom,
        WarmPoolStatus::Active,
        1,
        2,
    );
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 2, 2);
    harness.store.insert(record);

    // Member A takes the pool and stalls before applying replicas = 2.
    let stalled = harness
        .store
        .take_pool_op(&pool_id, PoolOpKind::ResizePool, "cma-a", NOW)
        .await
        .unwrap()
        .unwrap();
    let stale = stalled.target.op_lease.clone().unwrap();
    // The operator resizes to 4; member B takes over the expired lease and applies it.
    harness
        .store
        .state()
        .targets
        .get_mut(&pool_id)
        .unwrap()
        .target
        .target_replicas = 4;
    let later = NOW + 6_000;
    let record = harness.store.target(&pool_id);
    let applied = harness
        .reconciler()
        .reconcile(&record, &[], "cma-b", later)
        .await
        .unwrap();
    assert_eq!(applied, PoolStep::Converged);
    assert_eq!(
        harness.control.state().pools[&pool_id].op_fence,
        stale.op_fence + 1
    );

    // A resumes: the provider refuses its fence and storage refuses its record.
    let late = harness
        .control
        .reconcile(&PoolReconcile {
            pool_id: pool_id.clone(),
            configuration: stalled.configuration.clone(),
            target_replicas: 2,
            op_id: stale.op_id.clone(),
            op_fence: stale.op_fence,
            release_seq: stalled.target.release_seq,
        })
        .await;
    assert_eq!(late, Err(PoolControlError::Superseded));
    let recorded = harness
        .store
        .record_reconcile(&pool_id, &stale, None, None, later)
        .await
        .unwrap();
    assert!(!recorded);
    assert_eq!(harness.control.state().pools[&pool_id].desired, 4);
    assert_eq!(harness.store.target(&pool_id).target.target_replicas, 4);
}

#[tokio::test]
async fn a_provider_failure_is_recorded_and_retried_under_the_same_lease() {
    let harness = Harness::new();
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OperatorCustom,
        WarmPoolStatus::Active,
        1,
        3,
    );
    record.binding = None;
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    harness.control.state().unavailable = Some("provider timed out".into());
    let reconciler = harness.reconciler();

    let failed = step(&harness, &reconciler, &pool_id, NOW).await;
    assert_eq!(failed, PoolStep::Failed("provider timed out".into()));
    let held = harness.store.target(&pool_id);
    assert_eq!(
        held.last_reconciliation_failure.as_deref(),
        Some("provider timed out")
    );
    let fence = held.target.op_lease.clone().unwrap().op_fence;

    harness.control.state().unavailable = None;
    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW + 1_000).await,
        PoolStep::Converged
    );
    let settled = harness.store.target(&pool_id);
    assert!(settled.last_reconciliation_failure.is_none());
    assert!(settled.target.op_lease.is_none());
    assert_eq!(harness.control.state().pools[&pool_id].op_fence, fence);
}

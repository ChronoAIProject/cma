//! `PoolOp 3`, `PoolOp 5` and fence invariants of the pool target reconciler.
use std::sync::Arc;

use cma_pools::reconcile_pool_policy::PoolServePlan;
use layer2_core::warm_pool::{
    PoolOpKind, WarmPoolLane, WarmPoolMode, WarmPoolStatus, DEFAULT_COLD_IDLE_TTL_MS,
};
use layer3_adapter::agent_sandbox::{PoolReconcileTrace, PoolWriteDecision};

use super::super::cold::ColdPools;
use super::super::ports::{
    PoolControl, PoolControlError, PoolObservation, PoolReconcile, PoolStore, PoolTransition,
};
use super::super::reconciler::{serve_plan, PoolStep, PoolTargetReconciler};
use super::fake_store::StoreState;
use super::fakes::{image, spec, target, FakePlanner, Harness, Wake, MEMBER};
use super::{lane_buckets, NOW};

fn set_claims(harness: &Harness, pool_id: &str, active_claims: u64) {
    harness
        .store
        .state()
        .targets
        .get_mut(pool_id)
        .unwrap()
        .target
        .active_claims = active_claims;
}

/// An active on-demand cold pool whose last claim detached at `detached_at_ms`.
fn idle_cold_pool(harness: &Harness, detached_at_ms: i64, active_claims: u64) -> String {
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OnDemandCold,
        WarmPoolStatus::Active,
        9,
        0,
    );
    record.target.last_detached_at_ms = detached_at_ms;
    record.target.idle_ttl_ms = Some(DEFAULT_COLD_IDLE_TTL_MS);
    record.target.active_claims = active_claims;
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 0, 0);
    harness.store.insert(record);
    pool_id
}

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
    let idle_step = step(&harness, &reconciler, &pool_id, idle - 1_000).await;
    assert_eq!(idle_step, PoolStep::IdleUntil(idle));
    assert_eq!(idle_step.retry_at_ms(), Some(idle));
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
    harness.wake.take();
    assert_eq!(
        step(&harness, &reconciler, &pool_id, idle + 5_000).await,
        PoolStep::Retired
    );
    assert!(harness.wake.take().is_empty());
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
        expected_selected: None,
        pool_id: &pool_id,
        expected_revision: harness.store.target(&pool_id).revision,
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
        WarmPoolMode::LaneDefault,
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
    let mut trace = PoolReconcileTrace::default();
    let late = harness
        .control
        .reconcile(
            &PoolReconcile {
                pool_id: pool_id.clone(),
                configuration: stalled.configuration.clone(),
                target_replicas: 2,
                op_id: stale.op_id.clone(),
                op_fence: stale.op_fence,
                release_seq: stalled.target.release_seq,
            },
            &mut trace,
        )
        .await;
    assert_eq!(late, Err(PoolControlError::Superseded));
    // The refusal names both fences and attempted no provider write.
    assert!(trace.writes_attempted.is_empty());
    assert_eq!(
        trace.pool,
        Some(PoolWriteDecision::RefusedStaleFence {
            pool_uid: None,
            held_fence: stale.op_fence,
            observed_fence: stale.op_fence + 1,
        })
    );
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
        WarmPoolMode::LaneDefault,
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

#[tokio::test]
async fn an_idle_cold_pool_asks_to_be_revisited_exactly_when_its_ttl_ends() {
    let ttl_end = NOW + DEFAULT_COLD_IDLE_TTL_MS;
    let harness = Harness::new();
    let pool_id = idle_cold_pool(&harness, NOW, 0);
    let reconciler = harness.reconciler();
    for now_ms in [NOW + 1, ttl_end - 1] {
        let idle = step(&harness, &reconciler, &pool_id, now_ms).await;
        assert_eq!(idle, PoolStep::IdleUntil(ttl_end));
        assert_eq!(idle.retry_at_ms(), Some(ttl_end));
    }
    assert_eq!(
        step(&harness, &reconciler, &pool_id, ttl_end).await,
        PoolStep::Draining
    );
    assert_eq!(
        harness
            .store
            .target(&pool_id)
            .target
            .retire_eligible_after_ms,
        Some(ttl_end)
    );

    // An in-flight claim holds the pool without a timer; its settle wakes the pool.
    let claimed = Harness::new();
    let claimed_pool = idle_cold_pool(&claimed, NOW, 1);
    let held = step(
        &claimed,
        &claimed.reconciler(),
        &claimed_pool,
        NOW + 400_000,
    )
    .await;
    assert_eq!(held, PoolStep::Steady);
    assert_eq!(held.retry_at_ms(), None);

    // A later detach only moves the deadline later.
    let later = Harness::new();
    let later_pool = idle_cold_pool(&later, NOW + 60_000, 0);
    assert_eq!(
        step(&later, &later.reconciler(), &later_pool, NOW + 1).await,
        PoolStep::IdleUntil(ttl_end + 60_000)
    );

    // The timer costs no provider write.
    for fixture in [&harness, &claimed, &later] {
        assert_eq!(fixture.control.state().reconciles, 0);
    }
}

#[tokio::test]
async fn a_disabled_pool_keeps_its_members_until_in_flight_claims_settle() {
    let harness = Harness::new();
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        1,
        0,
    );
    record.target.active_claims = 2;
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 2, 2);
    harness.store.insert(record);
    let reconciler = harness.reconciler();
    let writes = harness.store.state().writes;

    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::WaitingForClaims
    );
    assert_eq!(harness.control.state().pools[&pool_id].desired, 2);
    assert_eq!(harness.control.state().reconciles, 0);
    assert_eq!(harness.store.state().writes, writes);

    // An admitted Disable holds the operation lease; waiting neither takes nor moves it.
    let admitted = harness
        .store
        .take_pool_op(&pool_id, PoolOpKind::ResizePool, "cma-admin", NOW)
        .await
        .unwrap()
        .unwrap()
        .target
        .op_lease
        .unwrap();
    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW + 1_000).await,
        PoolStep::WaitingForClaims
    );
    assert_eq!(
        harness.store.target(&pool_id).target.op_lease,
        Some(admitted.clone())
    );
    assert_eq!(harness.control.state().reconciles, 0);

    // Claims settled: the expired lease is taken over and replicas = 0 is applied.
    set_claims(&harness, &pool_id, 0);
    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW + 6_000).await,
        PoolStep::Converged
    );
    let control = harness.control.state();
    assert_eq!(control.pools[&pool_id].desired, 0);
    assert_eq!(control.pools[&pool_id].op_fence, admitted.op_fence + 1);
    assert_eq!(control.reconciles, 1);
}

#[tokio::test]
async fn a_draining_pool_scales_to_zero_only_after_its_claims_settle() {
    let harness = Harness::new();
    let mut record = target(
        WarmPoolLane::Machine,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Draining,
        1,
        0,
    );
    record.target.retire_eligible_after_ms = Some(NOW);
    record.target.active_claims = 1;
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 2, 2);
    harness.store.insert(record);
    let reconciler = harness.reconciler();

    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::WaitingForClaims
    );
    assert_eq!(harness.control.state().pools[&pool_id].desired, 2);
    assert_eq!(harness.control.state().reconciles, 0);

    set_claims(&harness, &pool_id, 0);
    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW).await,
        PoolStep::Converged
    );
    assert_eq!(harness.control.state().pools[&pool_id].desired, 0);
    assert_eq!(
        step(&harness, &reconciler, &pool_id, NOW + 1_000).await,
        PoolStep::Removing
    );
}

#[tokio::test]
async fn draining_claim_diagnostic_reports_once_after_a_cooldown() {
    use crate::store::outbox_debts::PoolClaimDiagnostic;
    use tracing::instrument::WithSubscriber as _;

    #[derive(Clone, Default)]
    struct Output(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let harness = Harness::new();
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Draining,
        1,
        0,
    );
    record.target.retire_eligible_after_ms = Some(NOW + 120_000);
    record.target.active_claims = 3;
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 2, 2);
    harness.store.insert(record);
    let guard_id = "d".repeat(64);
    harness.store.state().claim_diagnostics = vec![PoolClaimDiagnostic {
        guard_id: guard_id.clone(),
        origin_operation_kind: "prepared_refill",
        cleanup_outcome: "dead_letter",
        cleanup_error: Some("authority_mismatch"),
    }];
    let reconciler = harness.reconciler();
    let log = Output::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || writer.clone())
        .finish();

    async {
        for time in [NOW, NOW + 119_999, NOW + 120_000] {
            assert_eq!(
                step(&harness, &reconciler, &pool_id, time).await,
                PoolStep::WaitingForClaims
            );
            assert!(harness.store.state().claim_diagnostic_reads.is_empty());
            assert!(log.0.lock().unwrap().is_empty());
        }
        for time in [NOW + 120_001, NOW + 240_000] {
            assert_eq!(
                step(&harness, &reconciler, &pool_id, time).await,
                PoolStep::WaitingForClaims
            );
        }
    }
    .with_subscriber(subscriber)
    .await;

    assert_eq!(
        harness.store.state().claim_diagnostic_reads,
        [pool_id.clone()]
    );
    assert_eq!(harness.store.target(&pool_id).target.active_claims, 3);
    assert_eq!(harness.control.state().reconciles, 0);
    let output: serde_json::Value = serde_json::from_slice(&log.0.lock().unwrap()).unwrap();
    let fields = &output["fields"];
    assert_eq!(fields["message"], "warm_pool_v2_drain_claim_wait");
    assert_eq!(fields["pool_id"], pool_id);
    assert_eq!(fields["active_claims"], 3);
    assert_eq!(fields["lookup"], "ok");
    let guards: serde_json::Value =
        serde_json::from_str(fields["guards"].as_str().unwrap()).unwrap();
    assert_eq!(
        guards,
        serde_json::json!([{
            "guard_id": guard_id, "origin_operation_kind": "prepared_refill",
            "cleanup_outcome": "dead_letter", "cleanup_error": "authority_mismatch"
        }])
    );
}

#[tokio::test]
async fn draining_claim_diagnostic_refuses_lane_reference_without_claims() {
    let harness = Harness::new();
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Draining,
        1,
        0,
    );
    record.target.retire_eligible_after_ms = Some(NOW - 300_000);
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 0, 0);
    harness.store.insert(record);
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let mut lane = harness.store.lane(WarmPoolLane::Agent);
    lane.active_default_pool_id = Some(pool_id.clone());
    harness.store.set_lane(lane);

    assert_eq!(
        step(&harness, &harness.reconciler(), &pool_id, NOW).await,
        PoolStep::WaitingForClaims
    );
    assert!(harness.store.state().claim_diagnostic_reads.is_empty());
}

#[tokio::test]
async fn creation_and_non_zero_resizes_are_never_held_by_in_flight_claims() {
    // The claims wait while their cold pool is created.
    for status in [WarmPoolStatus::Preparing, WarmPoolStatus::Active] {
        let harness = Harness::new();
        let mut record = target(
            WarmPoolLane::Agent,
            WarmPoolMode::OnDemandCold,
            status,
            3,
            0,
        );
        record.binding = None;
        record.target.active_claims = 10;
        let pool_id = record.target.pool_id.clone();
        harness.store.insert(record);
        assert_eq!(
            step(&harness, &harness.reconciler(), &pool_id, NOW).await,
            PoolStep::Converged,
            "{status}"
        );
        let control = harness.control.state();
        assert_eq!(control.pools[&pool_id].desired, 0, "{status}");
        assert_eq!(control.reconciles, 1, "{status}");
    }

    // A nonzero resize to one replica takes effect immediately.
    let harness = Harness::new();
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        4,
        1,
    );
    record.target.active_claims = 2;
    let pool_id = record.target.pool_id.clone();
    harness.control.provide(&pool_id, 3, 3);
    harness.store.insert(record);
    assert_eq!(
        step(&harness, &harness.reconciler(), &pool_id, NOW).await,
        PoolStep::Converged
    );
    assert_eq!(harness.control.state().pools[&pool_id].desired, 1);
}

/// Retirement commits and removes the provider objects while
/// a leased resize waits before its provider call. The resumed attempt reads
/// the tombstone first: Superseded, no provider call and no durable write,
/// although its request is otherwise valid and the objects are absent.
#[tokio::test]
async fn a_reconcile_resumed_after_retirement_reaches_no_provider() {
    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        41,
        10,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record.clone());
    let tombstone = Arc::new(std::sync::Mutex::new(None));
    let (retired, retiring) = (tombstone.clone(), pool_id.clone());
    harness.store.state().after_take = Some(Box::new(move |state: &mut StoreState| {
        let record = state.targets.get_mut(&retiring).unwrap();
        let held = record.target.op_lease.take().unwrap();
        record.target.status = WarmPoolStatus::Retired;
        record.last_op_fence = held.op_fence + 2;
        record.revision += 1;
        *retired.lock().unwrap() = Some(record.clone());
    }));

    let step = harness
        .reconciler()
        .reconcile(&record, &[], MEMBER, NOW)
        .await
        .unwrap();
    assert_eq!(step, PoolStep::Superseded);
    let tombstone = tombstone.lock().unwrap().clone().unwrap();
    assert_eq!(harness.store.target(&pool_id), tombstone);
    assert_eq!(harness.store.state().record_reconciles, 0);
    let provider = harness.control.state();
    assert_eq!(provider.reconciles, 0);
    assert!(!provider.pools.contains_key(&pool_id));
    assert!(!provider.templates.contains(&pool_id));
}

/// The distinct control: the durable lease still holds, but the provider's
/// existing pool carries a greater fence. The provider is called and refuses
/// before any write, and the store is not written.
#[tokio::test]
async fn an_existing_pool_with_a_greater_fence_refuses_at_the_provider() {
    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        43,
        10,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record.clone());
    harness.control.provide(&pool_id, 1, 1);
    harness
        .control
        .state()
        .pools
        .get_mut(&pool_id)
        .unwrap()
        .op_fence = 99;

    let step = harness
        .reconciler()
        .reconcile(&record, &[], MEMBER, NOW)
        .await
        .unwrap();
    assert_eq!(step, PoolStep::Superseded);
    assert_eq!(harness.store.state().record_reconciles, 0);
    let provider = harness.control.state();
    assert_eq!(provider.reconciles, 1);
    assert_eq!(provider.pools[&pool_id].desired, 1);
    assert_eq!(provider.pools[&pool_id].op_fence, 99);
}

#[test]
fn matching_replicas_pending_upstream_observation_does_not_retrigger_converge() {
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        51,
        3,
    );
    let unobserved_match = PoolObservation {
        matches_binding: false,
        desired_replicas: 3,
        ready_replicas: 0,
        observed: false,
        deleting: false,
        op_fence: Some(1),
    };
    let needs_converge = |observation, target_replicas| {
        let mut record = record.clone();
        record.target.target_replicas = target_replicas;
        serve_plan(&record, observation, NOW) == PoolServePlan::Resize
    };
    assert!(!needs_converge(Some(unobserved_match), 3));
    assert!(needs_converge(Some(unobserved_match), 4));
    assert!(needs_converge(None, 3));
}

#[tokio::test]
async fn only_lane_default_retirement_wakes_the_lane_release_controller() {
    for (lane, mode, expected_wakes) in [
        (WarmPoolLane::Agent, WarmPoolMode::OnDemandCold, Vec::new()),
        (
            WarmPoolLane::Machine,
            WarmPoolMode::OperatorCustom,
            Vec::new(),
        ),
        (
            WarmPoolLane::Agent,
            WarmPoolMode::LaneDefault,
            vec![Wake::Lane(WarmPoolLane::Agent)],
        ),
        (
            WarmPoolLane::Machine,
            WarmPoolMode::LaneDefault,
            vec![Wake::Lane(WarmPoolLane::Machine)],
        ),
    ] {
        let harness = Harness::new();
        let record = target(lane, mode, WarmPoolStatus::Removing, 61, 0);
        let pool_id = record.target.pool_id.clone();
        harness.store.insert(record);
        assert_eq!(
            step(&harness, &harness.reconciler(), &pool_id, NOW).await,
            PoolStep::Retired
        );
        assert_eq!(harness.wake.take(), expected_wakes, "{lane:?} {mode:?}");
    }
}

#[tokio::test]
async fn ordinary_prepare_pass_settles_a_replaced_definition() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let mut row = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Preparing,
        3,
        0,
    );
    row.target.operator_replicas = Some(0);
    let id = row.target.pool_id.clone();
    harness.control.provide(&id, 0, 0);
    harness.control.state().pools.get_mut(&id).unwrap().binding = row.binding.clone();
    harness.store.insert(row);
    let result = step(&harness, &harness.reconciler(), &id, NOW).await;
    assert_eq!(
        harness.store.target(&id).target.status,
        WarmPoolStatus::Active,
        "replaced converged definition becomes Active at zero"
    );
    assert_eq!(result, PoolStep::Activated);
    assert_eq!(harness.control.state().reconciles, 0);
}

#[tokio::test]
async fn an_older_zero_cannot_settle_a_later_resize() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let mut row = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Preparing,
        9,
        0,
    );
    let id = row.target.pool_id.clone();
    row.target.operator_replicas = Some(0);
    row.last_op_fence = 3;
    harness.control.provide(&id, 0, 0);
    {
        let mut state = harness.control.state();
        let cached = state.pools.get_mut(&id).unwrap();
        cached.binding = row.binding.clone();
        cached.op_fence = 1;
        let mut live = cached.clone();
        live.ready = 1;
        live.op_fence = 2;
        state.live_pools.insert(id.clone(), live);
    }
    harness.store.insert(row);
    let worker = harness.reconciler();
    step(&harness, &worker, &id, NOW).await;
    assert_eq!(
        harness.store.target(&id).target.status,
        WarmPoolStatus::Preparing,
        "an earlier zero cannot settle the current resize"
    );
    harness
        .control
        .state()
        .live_pools
        .get_mut(&id)
        .unwrap()
        .ready = 0;
    assert_eq!(
        step(&harness, &worker, &id, NOW).await,
        PoolStep::Activated,
        "a live-confirmed zero can retain an older provider fence"
    );
}

//! Table 8.2 #1 and #2: disjoint shard ownership, takeover and a quiet steady state.
use std::sync::Arc;
use std::time::Duration;

use layer1_public::rest::admin::warm_pools::WarmPoolAdministration;
use layer2_core::warm_pool::{
    pool_shard_id, PoolOpKind, WarmPoolLane, WarmPoolMode, WarmPoolStatus,
    DEFAULT_COLD_IDLE_TTL_MS, SHARD_BUCKET_COUNT,
};
use layer3_adapter::agent_sandbox::PoolReconcileTrace;
use tokio::time::Instant;

use super::super::ports::{OwnedShards, PoolControl, PoolControlError, PoolReconcile, PoolStore};
use super::super::reconciler::PoolStep;
use super::super::scheduler::{next_deadline, SAFETY_SWEEP};
use super::fakes::{target, Harness, StaticShards};
use super::{operator, NOW};

const MEMBERS: [&str; 3] = ["cma-0", "cma-1", "cma-2"];

fn buckets_of(index: usize) -> Vec<u16> {
    (0..SHARD_BUCKET_COUNT)
        .filter(|bucket| usize::from(*bucket) % MEMBERS.len() == index)
        .collect()
}

/// Twenty unconverged operator pools: storage knows them, the provider does not.
fn pools(harness: &Harness) -> Vec<String> {
    (0..20)
        .map(|version| {
            let record = target(
                WarmPoolLane::Agent,
                WarmPoolMode::OperatorCustom,
                WarmPoolStatus::Active,
                version,
                1,
            );
            let pool_id = record.target.pool_id.clone();
            harness.store.insert(record);
            pool_id
        })
        .collect()
}

#[tokio::test]
async fn three_members_reconcile_disjoint_shards_covering_every_pool_once() {
    let harness = Harness::new();
    let pool_ids = pools(&harness);
    let mut converged = Vec::new();
    for (index, member) in MEMBERS.iter().enumerate() {
        let shards = Arc::new(StaticShards::of(member, buckets_of(index)));
        let report = harness.scheduler(shards).pass(NOW).await.unwrap();
        for (pool_id, step) in report.steps {
            assert_eq!(step.unwrap(), PoolStep::Converged);
            assert_eq!(usize::from(pool_shard_id(&pool_id)) % MEMBERS.len(), index);
            converged.push(pool_id);
        }
    }
    converged.sort();
    let mut expected = pool_ids;
    expected.sort();
    assert_eq!(converged, expected);
    assert_eq!(harness.control.state().reconciles, 20);
}

#[tokio::test]
async fn a_surviving_member_takes_over_a_lost_members_pool_after_its_lease_expires() {
    let harness = Harness::new();
    let pool_ids = pools(&harness);
    let pool_id = pool_ids
        .iter()
        .find(|pool_id| usize::from(pool_shard_id(pool_id)) % MEMBERS.len() == 0)
        .unwrap()
        .clone();
    // cma-0 took the pool for a resize and then disappeared.
    let lost = harness
        .store
        .take_pool_op(&pool_id, PoolOpKind::ResizePool, "cma-0", NOW)
        .await
        .unwrap()
        .unwrap()
        .target
        .op_lease
        .unwrap();
    let shards = Arc::new(StaticShards::of("cma-1", buckets_of(1)));
    let scheduler = harness.scheduler(shards.clone());
    shards.set(Some(OwnedShards {
        member_id: "cma-1".into(),
        buckets: (0..SHARD_BUCKET_COUNT).collect(),
    }));

    let before_expiry = scheduler.pass(NOW + 1_000).await.unwrap();
    let busy = before_expiry
        .steps
        .iter()
        .find(|(id, _)| *id == pool_id)
        .unwrap();
    assert!(matches!(busy.1, Ok(PoolStep::Busy)));

    let after_expiry = scheduler.pass(NOW + 6_000).await.unwrap();
    let taken = after_expiry
        .steps
        .iter()
        .find(|(id, _)| *id == pool_id)
        .unwrap();
    assert!(matches!(taken.1, Ok(PoolStep::Converged)));
    assert_eq!(
        harness.control.state().pools[&pool_id].op_fence,
        lost.op_fence + 1
    );

    // A late write from the lost member is refused without a provider change.
    let record = harness.store.target(&pool_id);
    let late = harness
        .control
        .reconcile(
            &PoolReconcile {
                pool_id: pool_id.clone(),
                configuration: record.configuration,
                target_replicas: 0,
                op_id: lost.op_id,
                op_fence: lost.op_fence,
                release_seq: record.target.release_seq,
            },
            &mut PoolReconcileTrace::default(),
        )
        .await;
    assert_eq!(late, Err(PoolControlError::Superseded));
    assert_eq!(harness.control.state().pools[&pool_id].desired, 1);
}

#[tokio::test]
async fn converged_pools_cost_no_write_and_no_provider_request() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    for pool_id in pools(&harness) {
        harness.control.provide(&pool_id, 1, 1);
    }
    let scheduler = harness.scheduler(harness.shards.clone());
    let admin = harness.admin();
    let writes = harness.store.state().writes;
    let reads = harness.store.state().reads;
    for pass in 0..10 {
        let report = scheduler.pass(NOW + pass * 1_000).await.unwrap();
        assert_eq!(report.steps.len(), 20);
        assert!(report
            .steps
            .iter()
            .all(|(_, step)| matches!(step, Ok(PoolStep::Steady))));
        assert_eq!(report.next_due_ms, None);
    }
    // A quiet pass is two indexed reads: owned targets and the two lane records.
    assert_eq!(harness.store.state().reads, reads + 20);
    for _ in 0..50 {
        let list = admin.list(&operator()).await.unwrap();
        assert_eq!(list.items.len(), 20);
    }
    assert_eq!(harness.store.state().writes, writes);
    let control = harness.control.state();
    assert_eq!((control.reconciles, control.retires), (0, 0));
}

#[tokio::test]
async fn the_earliest_cooldown_wakes_the_scheduler_before_its_safety_sweep() {
    let now = Instant::now();
    assert_eq!(next_deadline(NOW, None, now), now + SAFETY_SWEEP);
    assert_eq!(
        next_deadline(NOW, Some(NOW + 5_000), now),
        now + Duration::from_secs(5)
    );
    assert_eq!(
        next_deadline(NOW, Some(NOW + 600_000), now),
        now + SAFETY_SWEEP
    );
    assert_eq!(next_deadline(NOW, Some(NOW - 1), now), now);
}

#[tokio::test]
async fn an_idle_cold_pool_sets_the_next_due_time_to_its_ttl() {
    let harness = Harness::new();
    let mut record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OnDemandCold,
        WarmPoolStatus::Active,
        9,
        0,
    );
    record.target.last_detached_at_ms = NOW;
    record.target.idle_ttl_ms = Some(DEFAULT_COLD_IDLE_TTL_MS);
    harness.control.provide(&record.target.pool_id, 0, 0);
    harness.store.insert(record);

    let report = harness
        .scheduler(harness.shards.clone())
        .pass(NOW)
        .await
        .unwrap();
    let ttl_end = NOW + DEFAULT_COLD_IDLE_TTL_MS;
    assert_eq!(report.next_due_ms, Some(ttl_end));
    // Ten seconds before the TTL ends the scheduler sleeps ten seconds, not a safety sweep.
    let now = Instant::now();
    assert_eq!(
        next_deadline(ttl_end - 10_000, report.next_due_ms, now),
        now + Duration::from_secs(10)
    );
    assert_eq!(harness.control.state().reconciles, 0);
}

//! Tests for disjoint shard ownership, takeover, non-blocking scheduling, and steady state.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use layer1_public::rest::admin::warm_pools::WarmPoolAdministration;
use layer2_core::warm_pool::{
    pool_shard_id, LaneRelease, PermitAdmission, PoolMutationPermit, PoolOpKind, PoolOpLease,
    WarmPoolLane, WarmPoolMode, WarmPoolStatus, DEFAULT_COLD_IDLE_TTL_MS, SHARD_BUCKET_COUNT,
};
use layer3_adapter::agent_sandbox::{NativePoolBinding, PoolReconcileTrace};
use tokio::sync::{watch, Notify};
use tokio::time::Instant;

use super::super::ports::{
    now_ms, AdminAdmission, AdminPoolWrite, CandidateStage, ColdTargetRequest, LanePromotion,
    MutationRequest, OwnedShards, PoolControl, PoolControlError, PoolReconcile, PoolStore,
    PoolTargetRecord, PoolTransition, PoolWake, WarmPoolV2Error,
};
use super::super::reconciler::{PoolStep, PoolTargetReconciler};
use super::super::scheduler::{next_deadline, ReconcileScheduler, SAFETY_SWEEP};
use super::fake_store::FakeStore;
use super::fakes::{target, Gate, Harness, StaticShards};
use super::{operator, NOW};

const MEMBERS: [&str; 3] = ["cma-0", "cma-1", "cma-2"];

fn buckets_of(index: usize) -> Vec<u16> {
    (0..SHARD_BUCKET_COUNT)
        .filter(|bucket| usize::from(*bucket) % MEMBERS.len() == index)
        .collect()
}

/// Twenty unconverged on-demand pools: storage knows them, the provider does not.
fn pools(harness: &Harness) -> Vec<String> {
    (0..20)
        .map(|version| {
            let mut record = target(
                WarmPoolLane::Agent,
                WarmPoolMode::OnDemandCold,
                WarmPoolStatus::Active,
                version,
                0,
            );
            record.target.active_claims = 1;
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
    assert_eq!(harness.control.state().pools[&pool_id].desired, 0);
}

#[tokio::test]
async fn converged_pools_cost_no_write_and_no_provider_request() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    for pool_id in pools(&harness) {
        harness.control.provide(&pool_id, 0, 0);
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

struct NotifyWake(Arc<Notify>);

impl PoolWake for NotifyWake {
    fn pool_committed(&self, _pool_id: &str) {
        self.0.notify_one();
    }

    fn lane_committed(&self, _lane: WarmPoolLane) {}

    fn prepared_cutover(&self, _lane: WarmPoolLane) {}
}

/// Wraps `FakeStore`, counting `take_pool_op` calls per pool and holding one
/// `take_pool_op` on `hold_pool` right after the lease is granted (the exact
/// FP5 position before `Authority::read` and `admit_mutation`).
struct HoldAfterTakeStore {
    inner: Arc<FakeStore>,
    hold_pool: String,
    gate: Mutex<Option<Gate>>,
    take_counts: Mutex<HashMap<String, usize>>,
}

impl HoldAfterTakeStore {
    fn new(inner: Arc<FakeStore>, hold_pool: String, gate: Gate) -> Self {
        Self {
            inner,
            hold_pool,
            gate: Mutex::new(Some(gate)),
            take_counts: Mutex::new(HashMap::new()),
        }
    }

    fn take_count(&self, pool_id: &str) -> usize {
        self.take_counts
            .lock()
            .unwrap()
            .get(pool_id)
            .copied()
            .unwrap_or(0)
    }
}

#[async_trait]
impl PoolStore for HoldAfterTakeStore {
    async fn pending_claim_diagnostics(
        &self,
        pool_id: &str,
    ) -> Result<Vec<crate::store::outbox_debts::PoolClaimDiagnostic>, WarmPoolV2Error> {
        self.inner.pending_claim_diagnostics(pool_id).await
    }

    async fn seed_lane_releases(&self, now_ms: i64) -> Result<(), WarmPoolV2Error> {
        self.inner.seed_lane_releases(now_ms).await
    }

    async fn lane_releases(&self, shards: &[u16]) -> Result<Vec<LaneRelease>, WarmPoolV2Error> {
        self.inner.lane_releases(shards).await
    }

    async fn stage_lane_candidate(
        &self,
        stage: &CandidateStage<'_>,
    ) -> Result<bool, WarmPoolV2Error> {
        self.inner.stage_lane_candidate(stage).await
    }

    async fn promote_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        expected_op_fence: u64,
        owner_member: &str,
        cooldown_ms: i64,
        now_ms: i64,
    ) -> Result<LanePromotion, WarmPoolV2Error> {
        self.inner
            .promote_lane_candidate(
                lane,
                expected_release_seq,
                candidate_pool_id,
                expected_op_fence,
                owner_member,
                cooldown_ms,
                now_ms,
            )
            .await
    }

    async fn abort_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        self.inner
            .abort_lane_candidate(lane, expected_release_seq, candidate_pool_id, now_ms)
            .await
    }

    async fn retarget_lane_default(
        &self,
        lane: WarmPoolLane,
        pool_id: &str,
        target_replicas: u32,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        self.inner
            .retarget_lane_default(lane, pool_id, target_replicas, now_ms)
            .await
    }

    async fn pool_targets(&self, shards: &[u16]) -> Result<Vec<PoolTargetRecord>, WarmPoolV2Error> {
        self.inner.pool_targets(shards).await
    }

    async fn pool_target(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolTargetRecord>, WarmPoolV2Error> {
        self.inner.pool_target(pool_id).await
    }

    async fn admin_inventory(
        &self,
    ) -> Result<(Vec<PoolTargetRecord>, Vec<LaneRelease>), WarmPoolV2Error> {
        self.inner.admin_inventory().await
    }

    async fn ensure_cold_target(
        &self,
        request: &ColdTargetRequest<'_>,
    ) -> Result<PoolTargetRecord, WarmPoolV2Error> {
        self.inner.ensure_cold_target(request).await
    }

    async fn take_pool_op(
        &self,
        pool_id: &str,
        op_kind: PoolOpKind,
        owner_member: &str,
        now_ms: i64,
    ) -> Result<Option<PoolTargetRecord>, WarmPoolV2Error> {
        *self
            .take_counts
            .lock()
            .unwrap()
            .entry(pool_id.to_owned())
            .or_insert(0) += 1;
        let held = self
            .inner
            .take_pool_op(pool_id, op_kind, owner_member, now_ms)
            .await?;
        if held.is_some() && pool_id == self.hold_pool {
            let gate = self.gate.lock().unwrap().take();
            if let Some(gate) = gate {
                gate.reached.notify_one();
                gate.release.notified().await;
            }
        }
        Ok(held)
    }

    async fn transition_pool(&self, edge: &PoolTransition<'_>) -> Result<bool, WarmPoolV2Error> {
        self.inner.transition_pool(edge).await
    }

    async fn admit_mutation(
        &self,
        request: &MutationRequest<'_>,
    ) -> Result<PermitAdmission, WarmPoolV2Error> {
        self.inner.admit_mutation(request).await
    }

    async fn settle_mutation(
        &self,
        pool_id: &str,
        permit_id: &str,
    ) -> Result<bool, WarmPoolV2Error> {
        self.inner.settle_mutation(pool_id, permit_id).await
    }

    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, WarmPoolV2Error> {
        self.inner.mutation_permit(pool_id).await
    }

    async fn record_reconcile(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        binding: Option<&NativePoolBinding>,
        failure: Option<&str>,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        self.inner
            .record_reconcile(pool_id, lease, binding, failure, now_ms)
            .await
    }

    async fn admit_admin_write(
        &self,
        write: &AdminPoolWrite,
        ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
    ) -> Result<AdminAdmission, WarmPoolV2Error> {
        self.inner.admit_admin_write(write, ready).await
    }
}

async fn wait_until(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !predicate() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("condition was not satisfied within timeout");
}

/// A reconcile held on `C1` rev 1 must not head-of-line block another target
/// `C2`, must deduplicate repeated wakes for the same `(pool_id, revision,
/// status)`, and must allow `C1` rev 2 (`Draining`) to retire while rev 1 is
/// still held; once rev 1 unblocks it observes the tombstone and performs zero
/// provider writes.
#[tokio::test]
async fn held_reconcile_does_not_block_other_targets_or_superseding_retirement() {
    let harness = Harness::new();
    harness.store.seed_lane_releases(now_ms()).await.unwrap();

    let mut c1_record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Preparing,
        51,
        1,
    );
    c1_record.binding = None;
    let c1 = c1_record.target.pool_id.clone();
    harness.store.insert(c1_record);

    let mut c2_record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        52,
        1,
    );
    c2_record.binding = None;
    let c2 = c2_record.target.pool_id.clone();
    harness.store.insert(c2_record);

    let gate = Gate::default();
    let store = Arc::new(HoldAfterTakeStore::new(
        harness.store.clone(),
        c1.clone(),
        gate.clone(),
    ));
    let pool_wake = Arc::new(Notify::new());
    let wake = Arc::new(NotifyWake(pool_wake.clone()));
    let reconciler = Arc::new(PoolTargetReconciler::new(
        store.clone(),
        harness.control.clone(),
        wake,
    ));
    let scheduler = Arc::new(ReconcileScheduler::new(
        store.clone(),
        reconciler,
        harness.shards.clone(),
    ));

    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(scheduler.run(pool_wake.clone(), harness.control.changed(), stopped));

    // Wait for C1 rev 1 to acquire its lease and pause before admit_mutation.
    tokio::time::timeout(Duration::from_secs(5), gate.reached.notified())
        .await
        .expect("C1 rev 1 reached hold gate");
    let held_lease = harness.store.target(&c1).target.op_lease.unwrap();
    assert_eq!(store.take_count(&c1), 1);
    assert!(!harness.control.state().pools.contains_key(&c1));

    // (i) C2 on the same scheduler converges without waiting for C1 rev 1.
    wait_until(|| {
        harness
            .control
            .state()
            .pools
            .get(&c2)
            .is_some_and(|pool| pool.desired == 1)
    })
    .await;

    // Duplicate wakes while C1 rev 1 is still held must not launch another
    // attempt for the identical (pool_id, revision, status); inserting C3 and
    // awaiting its convergence proves a subsequent pass actually executed.
    let mut c3_record = target(
        WarmPoolLane::Machine,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        53,
        1,
    );
    c3_record.binding = None;
    let c3 = c3_record.target.pool_id.clone();
    harness.store.insert(c3_record);
    pool_wake.notify_one();
    harness.control.changed().unwrap().notify_waiters();
    wait_until(|| {
        harness
            .control
            .state()
            .pools
            .get(&c3)
            .is_some_and(|pool| pool.desired == 1)
    })
    .await;
    assert_eq!(store.take_count(&c1), 1);
    assert_eq!(harness.control.state().reconciles, 2);

    // (ii) Supersede C1 to rev 2 (Draining, op_lease = None): the scheduler
    // must advance C1 through Draining -> Removing -> Retired WHILE rev 1 is
    // still held at the gate.
    {
        let mut state = harness.store.state();
        let record = state.targets.get_mut(&c1).unwrap();
        record.target.status = WarmPoolStatus::Draining;
        record.target.target_replicas = 0;
        record.target.retire_eligible_after_ms = Some(now_ms());
        record.target.op_lease = None;
        record.revision += 1;
    }
    pool_wake.notify_one();

    wait_until(|| harness.store.target(&c1).target.status == WarmPoolStatus::Retired).await;
    let tombstone = harness.store.target(&c1);
    assert!(tombstone.last_op_fence > held_lease.op_fence);
    assert_eq!(tombstone.target.op_lease, None);
    let reconciles_before_release = harness.control.state().reconciles;
    let record_reconciles_before_release = harness.store.state().record_reconciles;
    assert_eq!(reconciles_before_release, 2);

    // Unblock rev 1 and drain cleanly on stop: rev 1 must observe the Retired
    // tombstone/fence and perform ZERO provider or durable writes.
    gate.release.notify_one();
    stop.send(true).unwrap();
    task.await.unwrap();

    let provider = harness.control.state();
    assert_eq!(provider.reconciles, reconciles_before_release);
    assert!(!provider.pools.contains_key(&c1));
    assert!(!provider.templates.contains(&c1));
    drop(provider);
    assert_eq!(harness.store.target(&c1), tombstone);
    assert_eq!(
        harness.store.state().record_reconciles,
        record_reconciles_before_release
    );
    assert!(harness.store.state().permits.is_empty());
    // Exactly 2 take_pool_op calls on C1: rev 1 PrepareCandidate + rev 3 RetirePool.
    assert_eq!(store.take_count(&c1), 2);
}

#[tokio::test(start_paused = true)]
async fn steady_step_metric_counts_once_per_scheduler_pass_not_once_per_target() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _local = ::metrics::set_default_local_recorder(&recorder);
    super::super::metrics::initialize();

    let harness = Harness::new();
    harness.store.seed_lane_releases(NOW).await.unwrap();
    let pool_ids = pools(&harness);
    assert_eq!(pool_ids.len(), 20);

    let scheduler = Arc::new(harness.scheduler(harness.shards.clone()));
    let first = scheduler.pass(NOW).await.unwrap();
    assert_eq!(first.steps.len(), 20);
    for pool_id in &pool_ids {
        harness.control.set_ready(pool_id, 1);
    }
    let second = scheduler.pass(NOW + 1_000).await.unwrap();
    assert_eq!(second.steps.len(), 20);

    // Two `run()` sweeps across 20 steady targets (8 immediate + 12 queued per sweep)
    // emit one `steady` step per sweep rather than multiplying by 20 targets.
    let pool_wake = Arc::new(Notify::new());
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(scheduler.run(pool_wake, harness.control.changed(), stopped));
    tokio::time::sleep(Duration::from_secs(1)).await;
    tokio::time::sleep(SAFETY_SWEEP).await;
    stop.send(true).unwrap();
    task.await.unwrap();

    let scrape = handle.render();
    for row in [
        "cma_warm_pool_controller_steps_total{controller=\"pool_target\",step=\"converged\"} 20",
        "cma_warm_pool_controller_steps_total{controller=\"pool_target\",step=\"steady\"} 3",
    ] {
        assert!(scrape.contains(row), "{row}\n{scrape}");
    }
}

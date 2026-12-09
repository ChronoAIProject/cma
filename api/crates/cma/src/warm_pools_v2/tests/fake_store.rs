//! In-memory `PoolStore` that enforces the WP-0 invariants guarded storage owns:
//! legal status edges with I2, monotonic fences, release-sequence CAS and the
//! three-state admission ledger.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use layer2_core::warm_pool::{
    validate_status_transition, LaneRelease, PermitAdmission, PoolMutationPermit, PoolOpKind,
    PoolOpLease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
};
use layer3_adapter::agent_sandbox::NativePoolBinding;

use super::super::ports::{
    AdminAdmission, AdminPoolWrite, CandidateStage, ColdTargetRequest, LanePromotion,
    MutationRequest, PoolStore, PoolTargetRecord, PoolTransition, WarmPoolV2Error,
};

#[derive(Clone, Debug)]
pub(super) struct Admission {
    pub(super) digest: String,
    pub(super) op_id: String,
    pub(super) pool_id: String,
    pub(super) settled: bool,
}

#[derive(Default)]
pub(super) struct StoreState {
    pub(super) lanes: HashMap<WarmPoolLane, LaneRelease>,
    pub(super) targets: HashMap<String, PoolTargetRecord>,
    /// The last lease each pool held, so fences stay monotonic after settlement.
    pub(super) last_leases: HashMap<String, PoolOpLease>,
    /// Pending keyed admin op_id awaiting reconciliation on each pool.
    pub(super) pending_admin_ops: HashMap<String, String>,
    pub(super) admissions: HashMap<(String, &'static str, String), Admission>,
    pub(super) writes: usize,
    pub(super) reads: usize,
    pub(super) seeds: usize,
    pub(super) seed_delay: Option<Duration>,
    /// Calls to `record_reconcile`, whatever they decided.
    pub(super) record_reconciles: usize,
    /// Runs once, right after the next lease is granted: what other members
    /// commit while that operation waits before its provider call.
    pub(super) after_take: Option<Box<dyn FnOnce(&mut StoreState) + Send>>,
    /// The provider mutation permit each target records.
    pub(super) permits: HashMap<String, PoolMutationPermit>,
    /// Runs once, inside the next permit admission before it decides: what
    /// another member commits between an attempt's read and its admission.
    pub(super) before_admit: Option<Box<dyn FnOnce(&mut StoreState) + Send>>,
    next_op: u64,
}

#[derive(Default)]
pub(super) struct FakeStore(pub(super) Mutex<StoreState>);

impl FakeStore {
    pub(super) fn state(&self) -> std::sync::MutexGuard<'_, StoreState> {
        self.0.lock().unwrap()
    }

    pub(super) fn insert(&self, record: PoolTargetRecord) {
        self.state()
            .targets
            .insert(record.target.pool_id.clone(), record);
    }

    pub(super) fn target(&self, pool_id: &str) -> PoolTargetRecord {
        self.state().targets[pool_id].clone()
    }

    pub(super) fn lane(&self, lane: WarmPoolLane) -> LaneRelease {
        self.state().lanes[&lane].clone()
    }

    pub(super) fn set_lane(&self, release: LaneRelease) {
        self.state().lanes.insert(release.lane, release);
    }
}

impl StoreState {
    /// Grant `owner` a successor lease that continues the pool's fence.
    fn grant(&mut self, pool_id: &str, kind: PoolOpKind, owner: &str, now_ms: i64) -> PoolOpLease {
        self.grant_with_op(pool_id, None, kind, owner, now_ms)
    }

    fn grant_with_op(
        &mut self,
        pool_id: &str,
        op_id: Option<String>,
        kind: PoolOpKind,
        owner: &str,
        now_ms: i64,
    ) -> PoolOpLease {
        let op_id = op_id.unwrap_or_else(|| {
            self.next_op += 1;
            format!("op-{}", self.next_op)
        });
        let previous = self.last_leases.get(pool_id);
        let mut lease = PoolOpLease::successor(None, op_id, kind, owner.into(), now_ms).unwrap();
        let floor = self
            .targets
            .get(pool_id)
            .map_or(0, |record| record.last_op_fence)
            .max(previous.map_or(0, |prev| prev.op_fence));
        lease.op_fence = floor + 1;
        self.last_leases.insert(pool_id.into(), lease.clone());
        lease
    }

    fn write(&mut self) {
        self.writes += 1;
    }
}

pub(super) fn record_for(
    target: WarmPoolTarget,
    configuration: layer3_adapter::agent_sandbox::NativePoolConfiguration,
) -> PoolTargetRecord {
    PoolTargetRecord {
        target,
        configuration,
        binding: None,
        last_reconciliation_failure: None,
        revision: 1,
        last_op_fence: 0,
        reconcile_requested: false,
    }
}

mod operations;

impl StoreState {
    pub(super) fn next_admin_op_id(&mut self) -> String {
        self.next_op += 1;
        format!("admin-op-{}", self.next_op)
    }

    pub(super) fn count_write(&mut self) {
        self.write();
    }
}

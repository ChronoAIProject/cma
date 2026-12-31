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
    pub(super) claim_diagnostic_reads: Vec<String>,
    pub(super) claim_diagnostics: Vec<crate::store::outbox_debts::PoolClaimDiagnostic>,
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

#[async_trait]
impl PoolStore for FakeStore {
    async fn pending_claim_diagnostics(
        &self,
        pool_id: &str,
    ) -> Result<Vec<crate::store::outbox_debts::PoolClaimDiagnostic>, WarmPoolV2Error> {
        let mut state = self.state();
        state.claim_diagnostic_reads.push(pool_id.to_owned());
        Ok(state.claim_diagnostics.clone())
    }

    async fn seed_lane_releases(&self, _now_ms: i64) -> Result<(), WarmPoolV2Error> {
        let delay = self.state().seed_delay;
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        let mut state = self.state();
        state.seeds += 1;
        for lane in WarmPoolLane::ALL {
            state
                .lanes
                .entry(lane)
                .or_insert_with(|| LaneRelease::bootstrap(lane));
        }
        Ok(())
    }

    async fn lane_releases(&self, shards: &[u16]) -> Result<Vec<LaneRelease>, WarmPoolV2Error> {
        let mut state = self.state();
        state.reads += 1;
        let mut lanes: Vec<LaneRelease> = state
            .lanes
            .values()
            .filter(|lane| shards.contains(&lane.shard_id))
            .cloned()
            .collect();
        lanes.sort_by_key(|lane| lane.lane.as_str());
        Ok(lanes)
    }

    async fn stage_lane_candidate(
        &self,
        stage: &CandidateStage<'_>,
    ) -> Result<bool, WarmPoolV2Error> {
        let mut state = self.state();
        let Some(lane) = state.lanes.get(&stage.lane).cloned() else {
            return Ok(false);
        };
        if lane.release_seq != stage.expected_release_seq || lane.candidate.is_some() {
            return Ok(false);
        }
        let pool_id = stage.candidate.pool_id.clone();
        state.next_op += 1;
        let lane_op_id = format!("stage:{}", state.next_op);
        let lane_lease = PoolOpLease::successor(
            lane.op_lease.as_ref(),
            lane_op_id,
            PoolOpKind::PrepareCandidate,
            stage.owner_member.into(),
            stage.now_ms,
        )
        .unwrap();
        let lease = state.grant(
            &pool_id,
            PoolOpKind::PrepareCandidate,
            stage.owner_member,
            stage.now_ms,
        );
        let mut staged = lane;
        staged.candidate = Some(stage.candidate.clone());
        staged.op_lease = Some(lane_lease);
        staged.validate()?;
        state.lanes.insert(stage.lane, staged);
        let record = record_for(
            WarmPoolTarget {
                pool_id: pool_id.clone(),
                shard_id: layer2_core::warm_pool::pool_shard_id(&pool_id),
                lane_machine: stage.lane.is_machine(),
                mode: WarmPoolMode::LaneDefault,
                status: WarmPoolStatus::Preparing,
                isolation_profile_sha256: stage.isolation_profile_sha256.into(),
                target_replicas: stage.target_replicas,
                operator_replicas: None,
                active_claims: 0,
                release_seq: stage.candidate.release_seq,
                retire_eligible_after_ms: None,
                last_detached_at_ms: stage.now_ms,
                idle_ttl_ms: None,
                op_lease: Some(lease),
            },
            stage.configuration.clone(),
        );
        state.targets.insert(pool_id, record);
        state.write();
        Ok(true)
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
        let mut state = self.state();
        let release = state.lanes[&lane].clone();
        let fence = release.op_lease.as_ref().map_or(0, |lease| lease.op_fence);
        let Some(candidate) = release.candidate.clone() else {
            return Ok(LanePromotion::Stale);
        };
        if release.release_seq != expected_release_seq || fence != expected_op_fence {
            return Ok(LanePromotion::Stale);
        }
        let Ok((mut promoted, superseded)) =
            release.promote_candidate(candidate_pool_id, candidate.release_seq, now_ms)
        else {
            return Ok(LanePromotion::Stale);
        };
        let promoted_lease = match release.op_lease.as_ref() {
            Some(lease) => lease
                .advance_for_promotion(owner_member.to_owned(), now_ms)
                .unwrap(),
            None => PoolOpLease::successor(
                None,
                format!("promote:{}:{}", lane.as_str(), promoted.release_seq),
                PoolOpKind::PromoteCandidate,
                owner_member.to_owned(),
                now_ms,
            )
            .unwrap(),
        };
        promoted.op_lease = Some(promoted_lease);
        state.lanes.insert(lane, promoted);
        let target = &mut state.targets.get_mut(candidate_pool_id).unwrap().target;
        validate_status_transition(target.status, WarmPoolStatus::Active, target.active_claims)
            .unwrap();
        target.status = WarmPoolStatus::Active;
        let superseded = superseded.filter(|old| old != candidate_pool_id);
        if let Some(old) = &superseded {
            let old = &mut state.targets.get_mut(old).unwrap().target;
            old.status = WarmPoolStatus::Draining;
            old.target_replicas = 0;
            old.retire_eligible_after_ms = Some(now_ms + cooldown_ms);
        }
        state.write();
        Ok(LanePromotion::Promoted {
            superseded_pool_id: superseded,
        })
    }

    async fn abort_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let mut state = self.state();
        let release = state.lanes.get_mut(&lane).unwrap();
        let matches = release
            .candidate
            .as_ref()
            .is_some_and(|candidate| candidate.pool_id == candidate_pool_id);
        if release.release_seq != expected_release_seq || !matches {
            return Ok(false);
        }
        release.candidate = None;
        if let Some(record) = state.targets.get_mut(candidate_pool_id) {
            let target = &mut record.target;
            let status = target.status;
            validate_status_transition(status, WarmPoolStatus::Draining, target.active_claims)
                .unwrap();
            target.status = WarmPoolStatus::Draining;
            target.target_replicas = 0;
            target.retire_eligible_after_ms = Some(now_ms);
            target.op_lease = None;
        }
        state.write();
        Ok(true)
    }

    async fn retarget_lane_default(
        &self,
        lane: WarmPoolLane,
        pool_id: &str,
        target_replicas: u32,
        _now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let mut state = self.state();
        if state.lanes[&lane].active_default_pool_id.as_deref() != Some(pool_id) {
            return Ok(false);
        }
        let record = state.targets.get_mut(pool_id).unwrap();
        record.target.target_replicas = target_replicas;
        record.revision += 1;
        state.write();
        Ok(true)
    }

    async fn pool_targets(&self, shards: &[u16]) -> Result<Vec<PoolTargetRecord>, WarmPoolV2Error> {
        let mut state = self.state();
        state.reads += 1;
        let mut records: Vec<PoolTargetRecord> = state
            .targets
            .values()
            .filter(|record| record.target.status != WarmPoolStatus::Retired)
            .filter(|record| shards.contains(&record.target.shard_id))
            .cloned()
            .collect();
        records.sort_by(|left, right| left.target.pool_id.cmp(&right.target.pool_id));
        Ok(records)
    }

    async fn pool_target(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolTargetRecord>, WarmPoolV2Error> {
        let mut state = self.state();
        state.reads += 1;
        Ok(state.targets.get(pool_id).cloned())
    }

    async fn admin_inventory(
        &self,
    ) -> Result<(Vec<PoolTargetRecord>, Vec<LaneRelease>), WarmPoolV2Error> {
        let state = self.state();
        let rows = state
            .targets
            .values()
            .filter(|r| r.target.status != WarmPoolStatus::Retired)
            .cloned()
            .collect();
        Ok((rows, state.lanes.values().cloned().collect()))
    }

    async fn ensure_cold_target(
        &self,
        request: &ColdTargetRequest<'_>,
    ) -> Result<PoolTargetRecord, WarmPoolV2Error> {
        let mut state = self.state();
        if let Some(record) = state.targets.get(request.pool_id) {
            if record.target.status != WarmPoolStatus::Retired {
                return Ok(record.clone());
            }
        }
        let lease = state.grant(
            request.pool_id,
            PoolOpKind::EnsureColdPool,
            request.owner_member,
            request.now_ms,
        );
        let record = record_for(
            WarmPoolTarget {
                pool_id: request.pool_id.into(),
                shard_id: layer2_core::warm_pool::pool_shard_id(request.pool_id),
                lane_machine: request.lane.is_machine(),
                mode: WarmPoolMode::OnDemandCold,
                status: WarmPoolStatus::Preparing,
                isolation_profile_sha256: request.isolation_profile_sha256.into(),
                target_replicas: 0,
                operator_replicas: None,
                active_claims: 0,
                release_seq: 0,
                retire_eligible_after_ms: None,
                last_detached_at_ms: request.now_ms,
                idle_ttl_ms: Some(request.idle_ttl_ms),
                op_lease: Some(lease),
            },
            request.configuration.clone(),
        );
        state.targets.insert(request.pool_id.into(), record.clone());
        state.write();
        Ok(record)
    }

    async fn take_pool_op(
        &self,
        pool_id: &str,
        op_kind: PoolOpKind,
        owner_member: &str,
        now_ms: i64,
    ) -> Result<Option<PoolTargetRecord>, WarmPoolV2Error> {
        let mut state = self.state();
        let current = state.targets[pool_id].target.op_lease.clone();
        let lease = match current {
            None => {
                let pending = state.pending_admin_ops.get(pool_id).cloned();
                state.grant_with_op(pool_id, pending, op_kind, owner_member, now_ms)
            }
            Some(lease) if now_ms < lease.lease_until_ms => {
                if lease.owner_member != owner_member {
                    return Ok(None);
                }
                lease.renew(now_ms).unwrap_or(lease)
            }
            Some(lease) if lease.owner_member == owner_member => {
                lease.reacquire_expired(now_ms).unwrap()
            }
            Some(lease) => lease.take_over(owner_member.into(), now_ms).unwrap(),
        };
        state.last_leases.insert(pool_id.into(), lease.clone());
        let record = state.targets.get_mut(pool_id).unwrap();
        record.last_op_fence = record.last_op_fence.max(lease.op_fence);
        record.target.op_lease = Some(lease);
        let record = record.clone();
        state.write();
        if let Some(meanwhile) = state.after_take.take() {
            meanwhile(&mut *state);
        }
        Ok(Some(record))
    }

    async fn admit_mutation(
        &self,
        request: &MutationRequest<'_>,
    ) -> Result<PermitAdmission, WarmPoolV2Error> {
        Ok(self.state().admit_mutation(request))
    }

    async fn settle_mutation(
        &self,
        pool_id: &str,
        permit_id: &str,
    ) -> Result<bool, WarmPoolV2Error> {
        Ok(self.state().settle_mutation(pool_id, permit_id))
    }

    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, WarmPoolV2Error> {
        Ok(self.state().permits.get(pool_id).cloned())
    }

    async fn transition_pool(&self, edge: &PoolTransition<'_>) -> Result<bool, WarmPoolV2Error> {
        let mut state = self.state();
        let removal = matches!(edge.to, WarmPoolStatus::Removing | WarmPoolStatus::Retired);
        if removal && state.permits.contains_key(edge.pool_id) {
            return Ok(false);
        }
        let record = state.targets.get_mut(edge.pool_id).unwrap();
        let target = &mut record.target;
        let fence = target.op_lease.as_ref().map(|lease| lease.op_fence);
        if record.revision != edge.expected_revision
            || target.status != edge.from
            || edge
                .expected_op_fence
                .is_some_and(|expected| fence != Some(expected))
            || validate_status_transition(edge.from, edge.to, target.active_claims).is_err()
        {
            return Ok(false);
        }
        target.status = edge.to;
        if edge.to == WarmPoolStatus::Draining {
            target.target_replicas = 0;
        }
        if edge.retire_eligible_after_ms.is_some() {
            target.retire_eligible_after_ms = edge.retire_eligible_after_ms;
        }
        if edge.to == WarmPoolStatus::Retired {
            target.op_lease = None;
            record.reconcile_requested = false;
        }
        record.revision += 1;
        if edge.to == WarmPoolStatus::Retired {
            state.pending_admin_ops.remove(edge.pool_id);
        }
        state.write();
        Ok(true)
    }

    async fn record_reconcile(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        binding: Option<&NativePoolBinding>,
        failure: Option<&str>,
        _now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error> {
        let mut state = self.state();
        state.record_reconciles += 1;
        let record = state.targets.get_mut(pool_id).unwrap();
        // Renewal moves only the expiry; the operation and its fence identify the lease.
        let stale = record
            .target
            .op_lease
            .as_ref()
            .is_none_or(|held| held.op_fence != lease.op_fence || held.op_id != lease.op_id);
        if stale {
            return Ok(false);
        }
        record.last_reconciliation_failure = failure.map(str::to_owned);
        if failure.is_none() {
            record.binding = binding.cloned().or_else(|| record.binding.clone());
            record.target.op_lease = None;
            record.reconcile_requested = false;
            record.revision += 1;
            state.pending_admin_ops.remove(pool_id);
            for admission in state.admissions.values_mut() {
                if admission.op_id == lease.op_id {
                    admission.settled = true;
                }
            }
        }
        state.write();
        Ok(true)
    }

    async fn admit_admin_write(
        &self,
        write: &AdminPoolWrite,
        _ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
    ) -> Result<AdminAdmission, WarmPoolV2Error> {
        super::fake_admin::admit(&mut self.state(), write)
    }
}

impl StoreState {
    pub(super) fn next_admin_op_id(&mut self) -> String {
        self.next_op += 1;
        format!("admin-op-{}", self.next_op)
    }

    pub(super) fn count_write(&mut self) {
        self.write();
    }
}

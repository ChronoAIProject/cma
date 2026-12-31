//! Seams through which Warm Pool v2 controllers reach durable state, the
//! provider's watch-backed pool view, cross-replica wakeups and shard placement.
//!
//! Every record here is a WP-0 domain aggregate or an existing provider type,
//! so the controllers stay independent of how storage and the provider encode
//! them. Storage implements [`PoolStore`] with its guarded transactions; the
//! provider implements [`PoolControl`] from its reflector cache.
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use layer2_core::warm_pool::{
    LaneCandidateRelease, LaneRelease, PermitAdmission, PoolMutationPermit, PoolOpKind,
    PoolOpLease, WarmPoolLane, WarmPoolModelError, WarmPoolStatus, WarmPoolTarget,
};
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolConfiguration, NativePoolSpec, PoolReconcileTrace,
};
use tokio::sync::Notify;

use crate::store::outbox_debts::PoolClaimDiagnostic;

/// Failures a Warm Pool v2 controller reports with its operation identity.
#[derive(Debug, thiserror::Error)]
pub(crate) enum WarmPoolV2Error {
    #[error("warm pool storage is unavailable: {0}")]
    Store(String),
    #[error("warm pool release source is unavailable: {0}")]
    Source(String),
    #[error("warm pool planner refused the configuration: {0}")]
    Plan(String),
    #[error("warm pool record is invalid: {0}")]
    Model(#[from] WarmPoolModelError),
}

/// One durable pool target with the provider configuration it was admitted with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PoolTargetRecord {
    pub(crate) target: WarmPoolTarget,
    pub(crate) configuration: NativePoolConfiguration,
    /// Provider identities recorded by the last successful reconcile.
    pub(crate) binding: Option<NativePoolBinding>,
    pub(crate) last_reconciliation_failure: Option<String>,
    /// Optimistic concurrency revision of the durable record.
    pub(crate) revision: u64,
    /// The greatest operation fence ever granted on this target.
    pub(crate) last_op_fence: u64,
    /// True when an admitted operator write awaits one provider reconcile pass.
    pub(crate) reconcile_requested: bool,
}

/// A candidate staging request; `target_replicas` is the candidate pool's warm target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CandidateStage<'a> {
    pub(crate) lane: WarmPoolLane,
    pub(crate) expected_release_seq: u64,
    pub(crate) candidate: &'a LaneCandidateRelease,
    pub(crate) configuration: &'a NativePoolConfiguration,
    pub(crate) isolation_profile_sha256: &'a str,
    pub(crate) target_replicas: u32,
    pub(crate) owner_member: &'a str,
    pub(crate) now_ms: i64,
}

/// Result of a fenced candidate promotion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LanePromotion {
    /// The lane now serves the candidate; the previous default, if any, is draining.
    Promoted { superseded_pool_id: Option<String> },
    /// The release sequence, candidate or fence moved; re-read before acting.
    Stale,
}

/// An on-demand cold target request for a custom image or resource shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ColdTargetRequest<'a> {
    pub(crate) pool_id: &'a str,
    pub(crate) lane: WarmPoolLane,
    pub(crate) configuration: &'a NativePoolConfiguration,
    pub(crate) isolation_profile_sha256: &'a str,
    pub(crate) idle_ttl_ms: i64,
    pub(crate) owner_member: &'a str,
    pub(crate) now_ms: i64,
}

/// A request to admit one provider reconcile of `lease` on `pool_id`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MutationRequest<'a> {
    pub(crate) pool_id: &'a str,
    pub(crate) lease: &'a PoolOpLease,
    pub(crate) permit: &'a PoolMutationPermit,
    /// How long the lease must still run at `now_ms`.
    pub(crate) margin_ms: i64,
    pub(crate) now_ms: i64,
}

/// One status edge, fenced by the operation that last held the pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PoolTransition<'a> {
    pub(crate) expected_selected: Option<bool>,
    pub(crate) pool_id: &'a str,
    pub(crate) from: WarmPoolStatus,
    pub(crate) to: WarmPoolStatus,
    pub(crate) expected_revision: u64,
    pub(crate) expected_op_fence: Option<u64>,
    pub(crate) retire_eligible_after_ms: Option<i64>,
    pub(crate) now_ms: i64,
}

/// An operator write admitted through the three-state idempotency ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AdminPoolWrite {
    pub(crate) caller_subject: String,
    /// Stable route tag such as `admin.warm_pools.configure`.
    pub(crate) route: &'static str,
    /// Absent only for unkeyed resize and reconcile requests.
    pub(crate) idempotency_key: Option<String>,
    /// `ingress_payload_digest` of the canonical request.
    pub(crate) payload_digest: String,
    pub(crate) pool_id: String,
    pub(crate) lane: WarmPoolLane,

    pub(crate) configuration: Option<NativePoolConfiguration>,
    pub(crate) isolation_profile_sha256: String,
    pub(crate) target_replicas: Option<u32>,
    /// Required for resize and reconcile, which name the revision they read.
    pub(crate) expected_revision: Option<u64>,
    pub(crate) owner_member: String,
    pub(crate) now_ms: i64,
}

/// The ledger's answer to an operator write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AdminAdmission {
    Ambiguous,
    Written {
        record: PoolTargetRecord,
        status: layer1_public::rest::admin::warm_pools::AdminWriteStatus,
        disabled_pool: Option<layer1_public::rest::admin::warm_pools::DisabledWarmPool>,
        replay: bool,
    },
    /// The key was reused with a different request.
    PayloadMismatch,
    /// The record moved past the revision the caller read.
    RevisionConflict,
    /// The pool's lifecycle no longer accepts this write.
    NotWritable(WarmPoolStatus),
    NotFound,
}

/// Durable Warm Pool v2 state. Reads use the shard-partial indexes; every
/// write is one guarded transaction that re-checks its expected fence.
#[async_trait]
pub(crate) trait PoolStore: Send + Sync {
    /// Read a bounded sample of outstanding claim guards for this pool.
    async fn pending_claim_diagnostics(
        &self,
        pool_id: &str,
    ) -> Result<Vec<PoolClaimDiagnostic>, WarmPoolV2Error>;
    /// Idempotently seed the `agent` and `machine` lane release records.
    async fn seed_lane_releases(&self, now_ms: i64) -> Result<(), WarmPoolV2Error>;
    async fn lane_releases(&self, shards: &[u16]) -> Result<Vec<LaneRelease>, WarmPoolV2Error>;
    /// Stage a candidate and upsert its `preparing` lane-default target.
    /// `false` means the lane's release sequence moved.
    async fn stage_lane_candidate(
        &self,
        stage: &CandidateStage<'_>,
    ) -> Result<bool, WarmPoolV2Error>;
    async fn promote_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        expected_op_fence: u64,
        owner_member: &str,
        cooldown_ms: i64,
        now_ms: i64,
    ) -> Result<LanePromotion, WarmPoolV2Error>;
    /// Clear the candidate and drain its pool, leaving the active default untouched.
    async fn abort_lane_candidate(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error>;
    /// Set the active lane default's warm target when its released target changed.
    async fn retarget_lane_default(
        &self,
        lane: WarmPoolLane,
        pool_id: &str,
        target_replicas: u32,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error>;
    async fn pool_targets(&self, shards: &[u16]) -> Result<Vec<PoolTargetRecord>, WarmPoolV2Error>;
    async fn pool_target(&self, pool_id: &str)
        -> Result<Option<PoolTargetRecord>, WarmPoolV2Error>;
    async fn admin_inventory(
        &self,
    ) -> Result<(Vec<PoolTargetRecord>, Vec<LaneRelease>), WarmPoolV2Error>;
    async fn ensure_cold_target(
        &self,
        request: &ColdTargetRequest<'_>,
    ) -> Result<PoolTargetRecord, WarmPoolV2Error>;
    /// Renew, reacquire or take over the pool's operation lease for `owner_member`.
    /// `None` means another member holds an unexpired lease. A pool's fence never
    /// decreases, including across settled operations.
    async fn take_pool_op(
        &self,
        pool_id: &str,
        op_kind: PoolOpKind,
        owner_member: &str,
        now_ms: i64,
    ) -> Result<Option<PoolTargetRecord>, WarmPoolV2Error>;
    async fn transition_pool(&self, edge: &PoolTransition<'_>) -> Result<bool, WarmPoolV2Error>;
    /// Record the request's permit on its target, in one write ordered with
    /// the target's status edges: only while the target is Preparing, Active
    /// or Draining, names exactly the request's lease with its margin left,
    /// carries no greater fence and records no other permit. Neither the
    /// Removing nor the Retired edge commits while a permit is recorded.
    async fn admit_mutation(
        &self,
        request: &MutationRequest<'_>,
    ) -> Result<PermitAdmission, WarmPoolV2Error>;
    /// Clear exactly `permit_id`; `false` when the target records another or none.
    async fn settle_mutation(
        &self,
        pool_id: &str,
        permit_id: &str,
    ) -> Result<bool, WarmPoolV2Error>;
    /// The permit the target records, if any.
    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, WarmPoolV2Error>;
    /// Record a reconcile under `lease`. Without `failure` the operation settles:
    /// its lease clears and any admitted operator write with `lease.op_id` settles.
    /// `false` means a newer lease holds the pool and nothing was written.
    async fn record_reconcile(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        binding: Option<&NativePoolBinding>,
        failure: Option<&str>,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2Error>;
    /// Admit an operator write. A keyed replay is answered from the ledger before
    /// the revision or lifecycle is checked, so a settled replay stays `Settled`
    /// after its own write advanced the revision or the pool began draining.
    async fn admit_admin_write(
        &self,
        write: &AdminPoolWrite,
        ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
    ) -> Result<AdminAdmission, WarmPoolV2Error>;
}

/// A watch-backed observation of one provider pool; reading it makes no request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PoolObservation {
    pub(crate) matches_binding: bool,
    pub(crate) desired_replicas: u32,
    pub(crate) ready_replicas: u32,
    pub(crate) observed: bool,
    pub(crate) deleting: bool,
    /// The newest operation fence the provider resources carry.
    pub(crate) op_fence: Option<u64>,
}

/// A fenced pool reconcile for the provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PoolReconcile {
    pub(crate) pool_id: String,
    pub(crate) configuration: NativePoolConfiguration,
    pub(crate) target_replicas: u32,
    pub(crate) op_id: String,
    pub(crate) op_fence: u64,
    pub(crate) release_seq: u64,
}

/// Progress of one pool's physical removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PoolRemoval {
    PendingPoolDeletion,
    PendingTemplateDeletion,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PoolControlError {
    /// A newer operation fence already owns the provider resources; nothing was written.
    #[error("a newer operation fence owns this pool")]
    Superseded,
    #[error("pool provider is unavailable: {0}")]
    Unavailable(String),
}

/// The provider's pool surface: reads come from its watch cache, writes are
/// fenced and never list.
#[async_trait]
pub(crate) trait PoolControl: Send + Sync {
    fn observe(&self, pool_id: &str) -> Option<PoolObservation> {
        self.observe_with_binding(pool_id, None)
    }
    /// Project counts and binding identity from one provider watch observation.
    fn observe_with_binding(
        &self,
        pool_id: &str,
        binding: Option<&NativePoolBinding>,
    ) -> Option<PoolObservation>;
    /// Confirm an older watch sample against the live, exact provider resources.
    async fn confirm_bound_zero(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<bool, WarmPoolV2Error>;
    /// Notified when the watch cache changes; `None` when the provider has no cache.
    fn changed(&self) -> Option<Arc<Notify>>;
    /// Wait up to `budget` for the initial cache sync; `false` when still syncing.
    async fn wait_initial_sync(&self, budget: Duration) -> bool;
    /// Reconcile the provider to `request`, recording in `trace` the provider
    /// mutations attempted and the decision reached for the pool.
    async fn reconcile(
        &self,
        request: &PoolReconcile,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolBinding, PoolControlError>;
    async fn retire(
        &self,
        pool_id: &str,
        expected_pool_uid: Option<&str>,
        expected_template_uid: Option<&str>,
    ) -> Result<PoolRemoval, PoolControlError>;
}

/// Post-commit hints routed to the current shard owner of a pool or lane.
pub(crate) trait PoolWake: Send + Sync {
    fn pool_committed(&self, pool_id: &str);
    fn lane_committed(&self, lane: WarmPoolLane);
    fn prepared_cutover(&self, lane: WarmPoolLane);
}

/// This member's current shard placement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnedShards {
    pub(crate) member_id: String,
    pub(crate) buckets: Vec<u16>,
}

impl OwnedShards {
    pub(crate) fn owns(&self, bucket: u16) -> bool {
        self.buckets.binary_search(&bucket).is_ok()
    }
}

pub(crate) trait ShardOwnership: Send + Sync {
    /// Sorted buckets this member owns; `None` while placement is not confirmed.
    fn owned(&self) -> Option<OwnedShards>;
    /// Current owner member for `bucket`, if confirmed placement assigns one.
    fn owner_of(&self, _bucket: u16) -> Option<String> {
        None
    }
}

/// A planned provider configuration with its static isolation profile digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlannedPool {
    pub(crate) configuration: NativePoolConfiguration,
    pub(crate) isolation_profile_sha256: String,
}

pub(crate) trait PoolPlanner: Send + Sync {
    fn plan(&self, spec: &NativePoolSpec) -> Result<PlannedPool, WarmPoolV2Error>;
}

/// Milliseconds since the Unix epoch on this member's clock.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

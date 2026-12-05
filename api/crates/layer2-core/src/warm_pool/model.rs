use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::operation_keys::{pool_shard_id, DeterministicKeyTree, SHARD_BUCKET_COUNT};
use crate::sandbox::lifecycle::OpExecPhase;

/// Maximum desired replica count permitted for a warm pool target.
pub const MAX_TARGET_REPLICAS: u32 = 1000;

/// Hard prewarm deadline for a single staged lane candidate (15 minutes).
pub const CANDIDATE_PREWARM_DEADLINE_MS: i64 = 900_000;

/// Cooldown before a superseded active default pool enters draining (2 minutes).
pub const DEFAULT_SUPERSEDED_COOLDOWN_MS: i64 = 120_000;

/// Default idle retention window for an on-demand zero-replica cold pool (5 minutes).
pub const DEFAULT_COLD_IDLE_TTL_MS: i64 = 300_000;

/// Reserved system owner sentinel for unowned prepared-buffer claim cleanup debts.
pub const SYSTEM_WARM_POOL_OWNER_ID: &str = "__cma_system_warm_pool__";

/// Terminal warm pool status wire names shared with guarded storage writes.
pub const TERMINAL_STATUS_NAMES: [&str; 1] = ["retired"];

/// Unified five-state lifecycle for all warm pool targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarmPoolStatus {
    Preparing,
    Active,
    Draining,
    Removing,
    /// Permanent irreversible tombstone latching release order against flashback.
    Retired,
}

impl WarmPoolStatus {
    pub const ALL: [Self; 5] = [
        Self::Preparing,
        Self::Active,
        Self::Draining,
        Self::Removing,
        Self::Retired,
    ];

    /// Stable wire and metric label value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Active => "active",
            Self::Draining => "draining",
            Self::Removing => "removing",
            Self::Retired => "retired",
        }
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Retired)
    }

    /// Only active pools may admit new claim leases.
    pub const fn accepts_claims(self) -> bool {
        matches!(self, Self::Active)
    }

    /// Invariant I2: removing and retired pools must have zero in-flight claims.
    pub const fn requires_zero_active_claims(self) -> bool {
        matches!(self, Self::Removing | Self::Retired)
    }
}

impl fmt::Display for WarmPoolStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Capacity management mode for a warm pool target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarmPoolMode {
    LaneDefault,
    OperatorCustom,
    OnDemandCold,
}

impl WarmPoolMode {
    pub const ALL: [Self; 3] = [Self::LaneDefault, Self::OperatorCustom, Self::OnDemandCold];

    /// Stable wire and metric label value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LaneDefault => "lane_default",
            Self::OperatorCustom => "operator_custom",
            Self::OnDemandCold => "on_demand_cold",
        }
    }
}

impl fmt::Display for WarmPoolMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Symmetric runtime release lanes governed by `LaneRelease`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarmPoolLane {
    Agent,
    Machine,
}

impl WarmPoolLane {
    pub const ALL: [Self; 2] = [Self::Agent, Self::Machine];

    /// Stable identifier used as the durable lane release key.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Machine => "machine",
        }
    }

    pub const fn is_machine(self) -> bool {
        matches!(self, Self::Machine)
    }

    pub const fn from_lane_machine(lane_machine: bool) -> Self {
        if lane_machine {
            Self::Machine
        } else {
            Self::Agent
        }
    }

    /// Deterministic shard bucket for this lane's release controller.
    pub fn shard_id(self) -> u16 {
        pool_shard_id(self.as_str())
    }
}

impl fmt::Display for WarmPoolLane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Durable control-plane operation kinds for warm pool and lane release custody.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolOpKind {
    PrepareCandidate,
    PromoteCandidate,
    EnsureColdPool,
    ResizePool,
    DrainPool,
    RetirePool,
}

impl PoolOpKind {
    /// Execution budget for an admitted pool or lane release operation.
    pub const fn hard_deadline(self) -> Duration {
        let seconds = match self {
            Self::PrepareCandidate => 900,
            Self::PromoteCandidate => 30,
            Self::EnsureColdPool | Self::ResizePool => 60,
            Self::DrainPool | Self::RetirePool => 180,
        };
        Duration::from_secs(seconds)
    }
}

/// Fenced custody lease for warm pool targets and lane releases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolOpLease {
    pub op_id: String,
    pub op_kind: PoolOpKind,
    pub op_fence: u64,
    /// Original fence for effect keys, captured on the first takeover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admitted_fence: Option<u64>,
    pub owner_member: String,
    pub lease_until_ms: i64,
    pub deadline_at_ms: i64,
    pub phase: OpExecPhase,
}

impl PoolOpLease {
    pub const LEASE_DURATION: Duration = Duration::from_secs(5);

    /// Build the successor lease for a new pool or lane operation.
    pub fn successor(
        previous: Option<&Self>,
        op_id: String,
        op_kind: PoolOpKind,
        owner_member: String,
        admitted_at_ms: i64,
    ) -> Option<Self> {
        if op_id.is_empty()
            || owner_member.is_empty()
            || previous.is_some_and(|lease| lease.op_id == op_id)
        {
            return None;
        }
        let op_fence = next_signed_u64(previous.map_or(0, |lease| lease.op_fence))?;
        let budget_ms = i64::try_from(op_kind.hard_deadline().as_millis()).ok()?;
        Some(Self {
            op_id,
            op_kind,
            op_fence,
            admitted_fence: None,
            owner_member,
            lease_until_ms: Self::lease_expiry(admitted_at_ms)?,
            deadline_at_ms: admitted_at_ms.checked_add(budget_ms)?,
            phase: OpExecPhase::Executing,
        })
    }

    /// Renew an unexpired incumbent lease.
    pub fn renew(&self, now_ms: i64) -> Option<Self> {
        let lease_until_ms = Self::lease_expiry(now_ms)?;
        if now_ms >= self.lease_until_ms || lease_until_ms < self.lease_until_ms {
            return None;
        }
        Some(Self {
            lease_until_ms,
            ..self.clone()
        })
    }

    /// Advance the write fence for another member taking over an in-flight operation.
    pub fn take_over(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        if owner_member.is_empty() || owner_member == self.owner_member {
            return None;
        }
        self.advance_custody(owner_member, now_ms)
    }

    /// Reacquire expired custody for the same member while advancing the write fence.
    pub fn reacquire_expired(&self, now_ms: i64) -> Option<Self> {
        if now_ms < self.lease_until_ms || self.owner_member.is_empty() {
            return None;
        }
        self.advance_custody(self.owner_member.clone(), now_ms)
    }

    fn advance_custody(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        Some(Self {
            op_fence: next_signed_u64(self.op_fence)?,
            admitted_fence: Some(self.originating_fence()),
            owner_member,
            lease_until_ms: Self::lease_expiry(now_ms)?,
            ..self.clone()
        })
    }

    /// The fence recorded when the operation originally acquired custody.
    pub fn originating_fence(&self) -> u64 {
        self.admitted_fence.unwrap_or(self.op_fence)
    }

    /// Derive stable effect keys across renewals, takeovers, and retries.
    pub fn effect_keys(&self, resource_id: impl Into<String>) -> DeterministicKeyTree {
        DeterministicKeyTree::new(resource_id, &self.op_id, self.originating_fence())
    }

    fn lease_expiry(now_ms: i64) -> Option<i64> {
        let lease_ms = i64::try_from(Self::LEASE_DURATION.as_millis()).ok()?;
        now_ms.checked_add(lease_ms)
    }
}

/// Validation errors for warm pool domain records.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WarmPoolModelError {
    #[error("warm pool field `{0}` must not be empty")]
    EmptyField(&'static str),
    #[error("warm pool field `{0}` must be a 64-character lowercase hex digest")]
    InvalidSha256(&'static str),
    #[error("warm pool shard_id {actual} does not match expected bucket {expected}")]
    ShardMismatch { expected: u16, actual: u16 },
    #[error("warm pool replica count {value} exceeds maximum {MAX_TARGET_REPLICAS}")]
    ReplicasOutOfRange { value: u32 },
    #[error("on-demand cold pool must keep target_replicas at 0, got {value}")]
    ColdPoolNonZeroReplicas { value: u32 },
    #[error("warm pool field `{0}` exceeds signed 64-bit durable integer range")]
    SignedRangeOverflow(&'static str),
    #[error("warm pool status `{status}` requires active_claims == 0, got {active_claims}")]
    NonZeroActiveClaimsInRemoval {
        status: WarmPoolStatus,
        active_claims: u64,
    },
    #[error("warm pool field `{0}` must be non-negative")]
    NegativeDuration(&'static str),
    #[error("candidate release sequence {candidate_seq} must exceed lane sequence {lane_seq}")]
    NonMonotonicCandidateSeq { lane_seq: u64, candidate_seq: u64 },
    #[error("candidate deadline {deadline_at_ms} precedes registration {registered_at_ms}")]
    InvalidCandidateWindow {
        registered_at_ms: i64,
        deadline_at_ms: i64,
    },
    #[error("pool claim lease op_fence must be positive")]
    ZeroFence,
}

/// Rejection reasons for lane candidate promotion attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CandidatePromotionError {
    #[error("no candidate release is currently staged on this lane")]
    NoActiveCandidate,
    #[error("candidate release sequence is stale or lower than the lane watermark")]
    StaleReleaseSeq,
    #[error("candidate pool identifier does not match the staged lane candidate")]
    CandidatePoolMismatch,
    #[error("staged candidate exceeded its prewarm deadline")]
    CandidateExpired,
}

/// Canonical domain aggregate for a warm capacity pool target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarmPoolTarget {
    /// Deterministic configuration digest (or generational suffix when recreated).
    pub pool_id: String,
    /// Durable shard bucket (`pool_shard_id(&pool_id)` in `0..1024`).
    pub shard_id: u16,
    /// `false` selects the agent lane; `true` selects the machine lane.
    pub lane_machine: bool,
    pub mode: WarmPoolMode,
    pub status: WarmPoolStatus,
    /// Content digest of the shared static isolation profile applied to pool members.
    pub isolation_profile_sha256: String,
    pub target_replicas: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_replicas: Option<u32>,
    /// Exact count of in-flight claim leases currently held against this pool.
    pub active_claims: u64,
    /// Monotonic release sequence latched permanently on retired tombstones.
    pub release_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retire_eligible_after_ms: Option<i64>,
    pub last_detached_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_ttl_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_lease: Option<PoolOpLease>,
}

impl WarmPoolTarget {
    /// Resolve the symmetric release lane for this pool target.
    pub const fn lane(&self) -> WarmPoolLane {
        WarmPoolLane::from_lane_machine(self.lane_machine)
    }

    /// Validate invariants I1/I2 and durable numeric/identity constraints.
    pub fn validate(&self) -> Result<(), WarmPoolModelError> {
        require_non_empty(&self.pool_id, "pool_id")?;
        let expected_shard = pool_shard_id(&self.pool_id);
        if self.shard_id >= SHARD_BUCKET_COUNT || self.shard_id != expected_shard {
            return Err(WarmPoolModelError::ShardMismatch {
                expected: expected_shard,
                actual: self.shard_id,
            });
        }
        require_sha256_hex(&self.isolation_profile_sha256, "isolation_profile_sha256")?;
        if self.target_replicas > MAX_TARGET_REPLICAS {
            return Err(WarmPoolModelError::ReplicasOutOfRange {
                value: self.target_replicas,
            });
        }
        if self.mode == WarmPoolMode::OnDemandCold && self.target_replicas != 0 {
            return Err(WarmPoolModelError::ColdPoolNonZeroReplicas {
                value: self.target_replicas,
            });
        }
        if let Some(operator_replicas) = self.operator_replicas {
            if operator_replicas > MAX_TARGET_REPLICAS {
                return Err(WarmPoolModelError::ReplicasOutOfRange {
                    value: operator_replicas,
                });
            }
        }
        require_signed_u64(self.active_claims, "active_claims")?;
        require_signed_u64(self.release_seq, "release_seq")?;
        if self.status.requires_zero_active_claims() && self.active_claims != 0 {
            return Err(WarmPoolModelError::NonZeroActiveClaimsInRemoval {
                status: self.status,
                active_claims: self.active_claims,
            });
        }
        if self.idle_ttl_ms.is_some_and(|ttl| ttl < 0) {
            return Err(WarmPoolModelError::NegativeDuration("idle_ttl_ms"));
        }
        Ok(())
    }

    /// True when a draining pool has zero in-flight claims and may advance to `Removing`.
    pub const fn is_ready_for_removal(&self) -> bool {
        matches!(self.status, WarmPoolStatus::Draining) && self.active_claims == 0
    }

    /// True when a superseded pool has passed its cutover cooldown window.
    pub const fn is_superseded_cooldown_elapsed(&self, now_ms: i64) -> bool {
        match self.retire_eligible_after_ms {
            Some(eligible_after_ms) => now_ms >= eligible_after_ms,
            None => false,
        }
    }

    /// True when an active on-demand cold pool has no active claims and exceeded its idle TTL.
    pub const fn is_cold_idle_expired(&self, now_ms: i64) -> bool {
        if !matches!(self.mode, WarmPoolMode::OnDemandCold)
            || !matches!(self.status, WarmPoolStatus::Active)
            || self.active_claims != 0
        {
            return false;
        }
        let ttl = match self.idle_ttl_ms {
            Some(value) if value >= 0 => value,
            _ => DEFAULT_COLD_IDLE_TTL_MS,
        };
        now_ms.saturating_sub(self.last_detached_at_ms) >= ttl
    }
}

/// Single staged candidate release attached to a `LaneRelease` with a 900s prewarm deadline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneCandidateRelease {
    pub pool_id: String,
    pub target_image: String,
    pub release_seq: u64,
    pub registered_at_ms: i64,
    pub deadline_at_ms: i64,
}

impl LaneCandidateRelease {
    /// Construct a candidate release pinned to the mandatory 900-second prewarm deadline.
    pub fn new(
        pool_id: String,
        target_image: String,
        release_seq: u64,
        registered_at_ms: i64,
    ) -> Result<Self, WarmPoolModelError> {
        let deadline_at_ms = registered_at_ms
            .checked_add(CANDIDATE_PREWARM_DEADLINE_MS)
            .ok_or(WarmPoolModelError::SignedRangeOverflow("deadline_at_ms"))?;
        let candidate = Self {
            pool_id,
            target_image,
            release_seq,
            registered_at_ms,
            deadline_at_ms,
        };
        candidate.validate()?;
        Ok(candidate)
    }

    /// True once the 900-second candidate prewarm budget has been reached or exceeded.
    pub const fn is_expired(&self, now_ms: i64) -> bool {
        now_ms >= self.deadline_at_ms
    }

    pub fn validate(&self) -> Result<(), WarmPoolModelError> {
        require_non_empty(&self.pool_id, "candidate.pool_id")?;
        require_non_empty(&self.target_image, "candidate.target_image")?;
        if self.release_seq == 0 {
            return Err(WarmPoolModelError::NonMonotonicCandidateSeq {
                lane_seq: 0,
                candidate_seq: 0,
            });
        }
        require_signed_u64(self.release_seq, "candidate.release_seq")?;
        if self.deadline_at_ms < self.registered_at_ms {
            return Err(WarmPoolModelError::InvalidCandidateWindow {
                registered_at_ms: self.registered_at_ms,
                deadline_at_ms: self.deadline_at_ms,
            });
        }
        Ok(())
    }
}

/// Authoritative single-track release pointer for either the `agent` or `machine` lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneRelease {
    pub lane: WarmPoolLane,
    pub shard_id: u16,
    /// Strictly monotonic release watermark blocking stale pointer flashbacks.
    pub release_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_default_pool_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_operator_replicas: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<LaneCandidateRelease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_lease: Option<PoolOpLease>,
}

impl LaneRelease {
    /// Seed an empty lane release authority record for startup bootstrap.
    pub fn bootstrap(lane: WarmPoolLane) -> Self {
        Self {
            lane,
            shard_id: lane.shard_id(),
            release_seq: 0,
            active_image: None,
            active_default_pool_id: None,
            active_operator_replicas: None,
            candidate: None,
            op_lease: None,
        }
    }

    pub fn validate(&self) -> Result<(), WarmPoolModelError> {
        let expected_shard = self.lane.shard_id();
        if self.shard_id >= SHARD_BUCKET_COUNT || self.shard_id != expected_shard {
            return Err(WarmPoolModelError::ShardMismatch {
                expected: expected_shard,
                actual: self.shard_id,
            });
        }
        require_signed_u64(self.release_seq, "release_seq")?;
        if let Some(active_image) = &self.active_image {
            require_non_empty(active_image, "active_image")?;
        }
        if let Some(pool_id) = &self.active_default_pool_id {
            require_non_empty(pool_id, "active_default_pool_id")?;
        }
        if let Some(replicas) = self.active_operator_replicas {
            if replicas > MAX_TARGET_REPLICAS {
                return Err(WarmPoolModelError::ReplicasOutOfRange { value: replicas });
            }
        }
        if let Some(candidate) = &self.candidate {
            candidate.validate()?;
            if candidate.release_seq <= self.release_seq {
                return Err(WarmPoolModelError::NonMonotonicCandidateSeq {
                    lane_seq: self.release_seq,
                    candidate_seq: candidate.release_seq,
                });
            }
        }
        Ok(())
    }

    /// Compute the next strictly higher release sequence across active and staged releases.
    pub fn next_release_seq(&self) -> Result<u64, WarmPoolModelError> {
        let high_water = self
            .candidate
            .as_ref()
            .map_or(self.release_seq, |candidate| {
                self.release_seq.max(candidate.release_seq)
            });
        next_signed_u64(high_water).ok_or(WarmPoolModelError::SignedRangeOverflow("release_seq"))
    }

    /// Stage a replacement candidate with a 900s deadline, returning any preempted candidate pool id.
    pub fn stage_candidate(
        &self,
        pool_id: String,
        target_image: String,
        registered_at_ms: i64,
    ) -> Result<(Self, Option<String>), WarmPoolModelError> {
        self.validate()?;
        let next_seq = self.next_release_seq()?;
        let candidate =
            LaneCandidateRelease::new(pool_id, target_image, next_seq, registered_at_ms)?;
        let preempted_pool_id = self.candidate.as_ref().map(|old| old.pool_id.clone());
        let updated = Self {
            candidate: Some(candidate),
            ..self.clone()
        };
        updated.validate()?;
        Ok((updated, preempted_pool_id))
    }

    /// Verify that a promotion request matches the staged, unexpired candidate and monotonic sequence.
    pub fn validate_candidate_promotion(
        &self,
        candidate_pool_id: &str,
        candidate_release_seq: u64,
        now_ms: i64,
    ) -> Result<&LaneCandidateRelease, CandidatePromotionError> {
        if candidate_release_seq <= self.release_seq {
            return Err(CandidatePromotionError::StaleReleaseSeq);
        }
        let Some(candidate) = self.candidate.as_ref() else {
            return Err(CandidatePromotionError::NoActiveCandidate);
        };
        if candidate.release_seq != candidate_release_seq {
            return Err(CandidatePromotionError::StaleReleaseSeq);
        }
        if candidate.pool_id != candidate_pool_id {
            return Err(CandidatePromotionError::CandidatePoolMismatch);
        }
        if candidate.is_expired(now_ms) {
            return Err(CandidatePromotionError::CandidateExpired);
        }
        Ok(candidate)
    }

    /// Atomically cut over the staged candidate to active, returning any superseded active pool id.
    pub fn promote_candidate(
        &self,
        candidate_pool_id: &str,
        candidate_release_seq: u64,
        now_ms: i64,
    ) -> Result<(Self, Option<String>), CandidatePromotionError> {
        let candidate = self
            .validate_candidate_promotion(candidate_pool_id, candidate_release_seq, now_ms)?
            .clone();
        let superseded_pool_id = self.active_default_pool_id.clone();
        let updated = Self {
            release_seq: candidate.release_seq,
            active_image: Some(candidate.target_image),
            active_default_pool_id: Some(candidate.pool_id),
            candidate: None,
            ..self.clone()
        };
        Ok((updated, superseded_pool_id))
    }

    /// True if `pool_id` currently serves as this lane's active default or staged candidate.
    pub fn is_pool_referenced(&self, pool_id: &str) -> bool {
        self.active_default_pool_id.as_deref() == Some(pool_id)
            || self
                .candidate
                .as_ref()
                .is_some_and(|candidate| candidate.pool_id == pool_id)
    }
}

/// Short-lived unique latch bounding one in-flight pool claim until adoption or physical cleanup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolClaimLease {
    /// Unique lowercase SHA-256 claim lease key derived from `DeterministicKeyTree::pool_claim_lease_key`.
    pub claim_key: String,
    pub pool_id: String,
    pub sandbox_id: String,
    pub owner_id: String,
    /// Deterministic 48-hex claim digest derived from `DeterministicKeyTree::pool_claim_name`.
    pub claim_name: String,
    pub op_id: String,
    pub op_fence: u64,
    pub created_at_ms: i64,
}

impl PoolClaimLease {
    pub fn validate(&self) -> Result<(), WarmPoolModelError> {
        require_sha256_hex(&self.claim_key, "claim_key")?;
        require_non_empty(&self.pool_id, "pool_id")?;
        require_non_empty(&self.sandbox_id, "sandbox_id")?;
        require_non_empty(&self.owner_id, "owner_id")?;
        require_non_empty(&self.claim_name, "claim_name")?;
        require_non_empty(&self.op_id, "op_id")?;
        if self.op_fence == 0 {
            return Err(WarmPoolModelError::ZeroFence);
        }
        require_signed_u64(self.op_fence, "op_fence")?;
        Ok(())
    }
}

fn require_non_empty(value: &str, field: &'static str) -> Result<(), WarmPoolModelError> {
    if value.is_empty() {
        return Err(WarmPoolModelError::EmptyField(field));
    }
    Ok(())
}

fn require_sha256_hex(value: &str, field: &'static str) -> Result<(), WarmPoolModelError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(WarmPoolModelError::InvalidSha256(field));
    }
    Ok(())
}

fn require_signed_u64(value: u64, field: &'static str) -> Result<(), WarmPoolModelError> {
    if i64::try_from(value).is_err() {
        return Err(WarmPoolModelError::SignedRangeOverflow(field));
    }
    Ok(())
}

fn next_signed_u64(previous: u64) -> Option<u64> {
    let next = i64::try_from(previous).ok()?.checked_add(1)?;
    u64::try_from(next).ok()
}

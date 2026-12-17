use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::operation_keys::{pool_shard_id, SHARD_BUCKET_COUNT};

use super::lease::PoolOpLease;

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

    /// When an active, unclaimed on-demand cold pool's idle TTL ends; `None` otherwise.
    pub const fn cold_idle_deadline_ms(&self) -> Option<i64> {
        if !matches!(self.mode, WarmPoolMode::OnDemandCold)
            || !matches!(self.status, WarmPoolStatus::Active)
            || self.active_claims != 0
        {
            return None;
        }
        let ttl = match self.idle_ttl_ms {
            Some(value) if value >= 0 => value,
            _ => DEFAULT_COLD_IDLE_TTL_MS,
        };
        Some(self.last_detached_at_ms.saturating_add(ttl))
    }

    /// True when an active on-demand cold pool has no active claims and exceeded its idle TTL.
    pub const fn is_cold_idle_expired(&self, now_ms: i64) -> bool {
        match self.cold_idle_deadline_ms() {
            Some(deadline) => now_ms >= deadline,
            None => false,
        }
    }
}

pub(super) fn require_non_empty(
    value: &str,
    field: &'static str,
) -> Result<(), WarmPoolModelError> {
    if value.is_empty() {
        return Err(WarmPoolModelError::EmptyField(field));
    }
    Ok(())
}

pub(super) fn require_sha256_hex(
    value: &str,
    field: &'static str,
) -> Result<(), WarmPoolModelError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(WarmPoolModelError::InvalidSha256(field));
    }
    Ok(())
}

pub(super) fn require_signed_u64(
    value: u64,
    field: &'static str,
) -> Result<(), WarmPoolModelError> {
    if i64::try_from(value).is_err() {
        return Err(WarmPoolModelError::SignedRangeOverflow(field));
    }
    Ok(())
}

pub(super) fn next_signed_u64(previous: u64) -> Option<u64> {
    let next = i64::try_from(previous).ok()?.checked_add(1)?;
    u64::try_from(next).ok()
}

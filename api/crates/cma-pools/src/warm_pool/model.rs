#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("model_spec.rs");

use std::fmt;

use serde::{Deserialize, Serialize};

use cma_types::operation_keys::pool_shard_id;

const _: () = assert!(cma_types::operation_keys::SHARD_BUCKET_COUNT == 1024);

use super::lease::PoolOpLease;

/// Maximum desired replica count permitted for a warm pool target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_TARGET_REPLICAS: u32 = 1000;

/// Hard prewarm deadline for a single staged lane candidate (15 minutes).
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CANDIDATE_PREWARM_DEADLINE_MS: i64 = 900_000;

/// Cooldown before a superseded active default pool enters draining (2 minutes).
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_SUPERSEDED_COOLDOWN_MS: i64 = 120_000;

/// Default idle retention window for an on-demand zero-replica cold pool (5 minutes).
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_COLD_IDLE_TTL_MS: i64 = 300_000;

/// Reserved system owner sentinel for unowned prepared-buffer claim cleanup debts.
pub const SYSTEM_WARM_POOL_OWNER_ID: &str = "__cma_system_warm_pool__";

/// Terminal warm pool status wire names shared with guarded storage writes.
pub const TERMINAL_STATUS_NAMES: [&str; 1] = ["retired"];

/// Unified five-state lifecycle for all warm pool targets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Hash)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures status_tag(self, r)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Active => "active",
            Self::Draining => "draining",
            Self::Removing => "removing",
            Self::Retired => "retired",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures status_terminal(self, r)))]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Retired)
    }

    /// Only active pools may admit new claim leases.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures status_accepts_claims(self, r)))]
    pub const fn accepts_claims(self) -> bool {
        matches!(self, Self::Active)
    }

    /// Invariant I2: removing and retired pools must have zero in-flight claims.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures status_requires_empty(self, r)))]
    pub const fn requires_zero_active_claims(self) -> bool {
        matches!(self, Self::Removing | Self::Retired)
    }
}

impl fmt::Display for WarmPoolStatus {
    // formal: core — Write only the verified stored status label to the formatter. | warm_pool::model::WarmPoolStatus::as_str
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Capacity management mode for a warm pool target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Hash)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum WarmPoolMode {
    LaneDefault,
    OperatorCustom,
    OnDemandCold,
}

impl WarmPoolMode {
    pub const ALL: [Self; 3] = [Self::LaneDefault, Self::OperatorCustom, Self::OnDemandCold];

    /// Stable wire and metric label value.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures mode_tag(self, r)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LaneDefault => "lane_default",
            Self::OperatorCustom => "operator_custom",
            Self::OnDemandCold => "on_demand_cold",
        }
    }
}

impl fmt::Display for WarmPoolMode {
    // formal: core — Write only the verified stored mode label to the formatter. | warm_pool::model::WarmPoolMode::as_str
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Symmetric runtime release lanes governed by `LaneRelease`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Hash)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum WarmPoolLane {
    Agent,
    Machine,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl WarmPoolLane {
    pub const ALL: [Self; 2] = [Self::Agent, Self::Machine];

    /// Stable identifier used as the durable lane release key.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lane_tag(self, r)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Machine => "machine",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures machine_lane(self, r)))]
    pub const fn is_machine(self) -> bool {
        matches!(self, Self::Machine)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lane_from_flag(lane_machine, r)))]
    pub const fn from_lane_machine(lane_machine: bool) -> Self {
        if lane_machine {
            Self::Machine
        } else {
            Self::Agent
        }
    }
}

impl WarmPoolLane {
    /// Deterministic shard bucket for this lane's release controller.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lane_shard(self, r)))]
    pub fn shard_id(self) -> u16 {
        // CRC32 of the fixed lane names, reduced to the 1024 pool buckets.
        match self {
            Self::Agent => 157,
            Self::Machine => 900,
        }
    }
}

impl fmt::Display for WarmPoolLane {
    // formal: core — Write only the verified stored lane label to the formatter. | warm_pool::model::WarmPoolLane::as_str
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Validation errors for warm pool domain records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum WarmPoolModelError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("warm pool field `{0}` must not be empty")
    )]
    EmptyField(&'static str),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("warm pool field `{0}` must be a 64-character lowercase hex digest")
    )]
    InvalidSha256(&'static str),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("warm pool shard_id {actual} does not match expected bucket {expected}")
    )]
    ShardMismatch { expected: u16, actual: u16 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("warm pool replica count {value} exceeds maximum {MAX_TARGET_REPLICAS}")
    )]
    ReplicasOutOfRange { value: u32 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("on-demand cold pool must keep target_replicas at 0, got {value}")
    )]
    ColdPoolNonZeroReplicas { value: u32 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("warm pool field `{0}` exceeds signed 64-bit durable integer range")
    )]
    SignedRangeOverflow(&'static str),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("warm pool status `{status}` requires active_claims == 0, got {active_claims}")
    )]
    NonZeroActiveClaimsInRemoval {
        status: WarmPoolStatus,
        active_claims: u64,
    },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("warm pool field `{0}` must be non-negative")
    )]
    NegativeDuration(&'static str),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("candidate release sequence {candidate_seq} must exceed lane sequence {lane_seq}")
    )]
    NonMonotonicCandidateSeq { lane_seq: u64, candidate_seq: u64 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("candidate deadline {deadline_at_ms} precedes registration {registered_at_ms}")
    )]
    InvalidCandidateWindow {
        registered_at_ms: i64,
        deadline_at_ms: i64,
    },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("pool claim lease op_fence must be positive")
    )]
    ZeroFence,
}

/// Canonical domain aggregate for a warm capacity pool target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub operator_replicas: Option<u32>,
    /// Exact count of in-flight claim leases currently held against this pool.
    pub active_claims: u64,
    /// Monotonic release sequence latched permanently on retired tombstones.
    pub release_seq: u64,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub retire_eligible_after_ms: Option<i64>,
    pub last_detached_at_ms: i64,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub idle_ttl_ms: Option<i64>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub op_lease: Option<PoolOpLease>,
}

impl WarmPoolTarget {
    /// Resolve the symmetric release lane for this pool target.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures target_lane(self, r)))]
    pub const fn lane(&self) -> WarmPoolLane {
        WarmPoolLane::from_lane_machine(self.lane_machine)
    }

    /// Validate invariants I1/I2 and durable numeric/identity constraints.
    // formal: core — Compute the CRC bucket before checking every target field. | warm_pool::model::validate_with_shard
    pub fn validate(&self) -> Result<(), WarmPoolModelError> {
        validate_with_shard(self, pool_shard_id(&self.pool_id))
    }

    /// True when a draining pool has zero in-flight claims and may advance to `Removing`.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures ready_to_remove(self, r)))]
    pub const fn is_ready_for_removal(&self) -> bool {
        matches!(self.status, WarmPoolStatus::Draining) && self.active_claims == 0
    }

    /// True when a superseded pool has passed its cutover cooldown window.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cooldown_elapsed(self, now_ms, r)))]
    pub const fn is_superseded_cooldown_elapsed(&self, now_ms: i64) -> bool {
        match self.retire_eligible_after_ms {
            Some(eligible_after_ms) => now_ms >= eligible_after_ms,
            None => false,
        }
    }

    /// When an active, unclaimed on-demand cold pool's idle TTL ends; `None` otherwise.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_deadline(self, r)))]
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
        match self.last_detached_at_ms.checked_add(ttl) {
            Some(end) => Some(end),
            None => Some(i64::MAX),
        }
    }

    /// True when an active on-demand cold pool has no active claims and exceeded its idle TTL.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_expiry(self, now_ms, r)))]
    pub const fn is_cold_idle_expired(&self, now_ms: i64) -> bool {
        match self.cold_idle_deadline_ms() {
            Some(deadline) => now_ms >= deadline,
            None => false,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures target_validation(pool, expected_shard, r)))]
pub fn validate_with_shard(
    pool: &WarmPoolTarget,
    expected_shard: u16,
) -> Result<(), WarmPoolModelError> {
    require_non_empty(pool.pool_id.as_str(), "pool_id")?;
    if pool.shard_id >= 1024 || pool.shard_id != expected_shard {
        return Err(WarmPoolModelError::ShardMismatch {
            expected: expected_shard,
            actual: pool.shard_id,
        });
    }
    require_sha256_hex(
        pool.isolation_profile_sha256.as_str(),
        "isolation_profile_sha256",
    )?;
    if pool.target_replicas > MAX_TARGET_REPLICAS {
        return Err(WarmPoolModelError::ReplicasOutOfRange {
            value: pool.target_replicas,
        });
    }
    if matches!(pool.mode, WarmPoolMode::OnDemandCold) && pool.target_replicas != 0 {
        return Err(WarmPoolModelError::ColdPoolNonZeroReplicas {
            value: pool.target_replicas,
        });
    }
    if let Some(operator_replicas) = pool.operator_replicas {
        if operator_replicas > MAX_TARGET_REPLICAS {
            return Err(WarmPoolModelError::ReplicasOutOfRange {
                value: operator_replicas,
            });
        }
    }
    require_signed_u64(pool.active_claims, "active_claims")?;
    require_signed_u64(pool.release_seq, "release_seq")?;
    if pool.status.requires_zero_active_claims() && pool.active_claims != 0 {
        return Err(WarmPoolModelError::NonZeroActiveClaimsInRemoval {
            status: pool.status,
            active_claims: pool.active_claims,
        });
    }
    if matches!(pool.idle_ttl_ms, Some(ttl) if ttl < 0) {
        return Err(WarmPoolModelError::NegativeDuration("idle_ttl_ms"));
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures nonempty_value(value, field, r)))]
pub fn require_non_empty(value: &str, field: &'static str) -> Result<(), WarmPoolModelError> {
    if value.is_empty() {
        return Err(WarmPoolModelError::EmptyField(field));
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures sha256_text(value, field, r)))]
pub fn require_sha256_hex(value: &str, field: &'static str) -> Result<(), WarmPoolModelError> {
    let bytes = value.as_bytes();
    if bytes.len() != 64
        || !bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == crate::runtime_pointer::hex_digit(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
    {
        return Err(WarmPoolModelError::InvalidSha256(field));
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures signed_value(value, field, r)))]
pub fn require_signed_u64(value: u64, field: &'static str) -> Result<(), WarmPoolModelError> {
    if i64::try_from(value).is_err() {
        return Err(WarmPoolModelError::SignedRangeOverflow(field));
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures signed_successor(previous, r)))]
pub fn next_signed_u64(previous: u64) -> Option<u64> {
    let next = i64::try_from(previous).ok()?.checked_add(1)?;
    u64::try_from(next).ok()
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WarmPoolStatus { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WarmPoolStatus { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WarmPoolMode { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WarmPoolMode { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WarmPoolLane { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WarmPoolLane { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for WarmPoolModelError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for WarmPoolModelError {}
#[cfg(verus_keep_ghost)]
impl serde::Serialize for WarmPoolTarget { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for WarmPoolTarget { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }

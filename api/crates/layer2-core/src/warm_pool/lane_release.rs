//! Authoritative single-track release pointer and candidate staging model per lane.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::operation_keys::SHARD_BUCKET_COUNT;

use super::lease::PoolOpLease;
use super::model::{
    next_signed_u64, require_non_empty, require_signed_u64, WarmPoolLane, WarmPoolModelError,
    CANDIDATE_PREWARM_DEADLINE_MS, MAX_TARGET_REPLICAS,
};

/// Durable non-terminal lifecycle status wire value for `LaneRelease` guarded writes.
pub const LANE_RELEASE_ACTIVE_STATUS: &str = "active";

/// Non-terminal status carried by `LaneRelease` records for guarded fence transitions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneReleaseStatus {
    #[default]
    Active,
}

impl LaneReleaseStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => LANE_RELEASE_ACTIVE_STATUS,
        }
    }
}

impl fmt::Display for LaneReleaseStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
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
    /// Persistent non-terminal lifecycle status (`"active"`) for guarded fence updates.
    #[serde(default)]
    pub status: LaneReleaseStatus,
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
            status: LaneReleaseStatus::Active,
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

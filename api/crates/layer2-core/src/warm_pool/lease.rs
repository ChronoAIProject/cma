//! Fenced control-plane custody leases and short-lived claim latches for warm pools.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::operation_keys::DeterministicKeyTree;
use crate::sandbox::lifecycle::OpExecPhase;

use super::model::{
    next_signed_u64, require_non_empty, require_sha256_hex, require_signed_u64, WarmPoolModelError,
};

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

    /// Advance custody and write fence for the member committing a staged lane promotion.
    /// Keeps `op_id` and `originating_fence()`, updates `owner_member`, increments `op_fence`,
    /// and refreshes `lease_until_ms` and `deadline_at_ms` from `now_ms`.
    pub fn advance_for_promotion(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        if owner_member.is_empty() {
            return None;
        }
        let budget_ms =
            i64::try_from(PoolOpKind::PromoteCandidate.hard_deadline().as_millis()).ok()?;
        Some(Self {
            op_kind: PoolOpKind::PromoteCandidate,
            op_fence: next_signed_u64(self.op_fence)?,
            admitted_fence: Some(self.originating_fence()),
            owner_member,
            lease_until_ms: Self::lease_expiry(now_ms)?,
            deadline_at_ms: now_ms.checked_add(budget_ms)?,
            phase: OpExecPhase::Executing,
            ..self.clone()
        })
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

/// One admitted provider reconcile of a pool operation, recorded on its
/// target before the first provider mutation. While a target records a
/// permit it admits no other reconcile and does not begin removal; only the
/// admitted attempt clears it, by its id, once that reconcile has completed
/// definitively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolMutationPermit {
    /// Unique to one reconcile attempt.
    pub permit_id: String,
    pub op_id: String,
    pub op_fence: u64,
    pub owner_member: String,
    pub admitted_at_ms: i64,
    /// The replica target the admitted reconcile requests.
    pub target_replicas: u32,
}

/// A target's answer to a request to admit a provider reconcile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermitAdmission {
    /// The permit is recorded; the reconcile may reach the provider.
    Admitted,
    /// Another reconcile's permit is still recorded.
    Pending(PoolMutationPermit),
    /// The target no longer admits this lease: removal began, a greater fence
    /// is recorded, or the lease is no longer held with time to spare.
    Refused,
}

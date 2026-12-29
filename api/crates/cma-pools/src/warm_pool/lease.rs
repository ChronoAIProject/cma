//! Fenced control-plane custody leases and short-lived claim latches for warm pools.

#[allow(unused_imports)]
use crate::proof_annotations::*;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_spec.rs");

use std::time::Duration;

use serde::{Deserialize, Serialize};

use cma_sandbox_domain::OpExecPhase;
use cma_types::operation_keys::DeterministicKeyTree;

use super::model::{
    next_signed_u64, require_non_empty, require_sha256_hex, require_signed_u64, WarmPoolModelError,
};

/// Durable control-plane operation kinds for warm pool and lane release custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Hash)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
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
    // formal: core — Convert the nonnegative operation budget from milliseconds to Duration. | warm_pool::lease::PoolOpKind::budget_ms
    pub const fn hard_deadline(self) -> Duration {
        Duration::from_millis(self.budget_ms() as u64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl PoolOpKind {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures deadline_budget(self, r)))]
    const fn budget_ms(self) -> i64 {
        match self {
            Self::PrepareCandidate => 900_000,
            Self::PromoteCandidate => 30_000,
            Self::EnsureColdPool | Self::ResizePool => 60_000,
            Self::DrainPool | Self::RetirePool => 180_000,
        }
    }
}

/// Fenced custody lease for warm pool targets and lane releases.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PoolOpLease {
    pub op_id: String,
    pub op_kind: PoolOpKind,
    pub op_fence: u64,
    /// Original fence for effect keys, captured on the first takeover.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    admitted_fence: Option<u64>,
    pub owner_member: String,
    pub lease_until_ms: i64,
    pub deadline_at_ms: i64,
    pub phase: OpExecPhase,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Clone for PoolOpLease {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures same_lease(self, &r)))]
    fn clone(&self) -> Self {
        Self {
            op_id: self.op_id.as_str().to_owned(),
            op_kind: self.op_kind,
            op_fence: self.op_fence,
            admitted_fence: self.admitted_fence,
            owner_member: self.owner_member.as_str().to_owned(),
            lease_until_ms: self.lease_until_ms,
            deadline_at_ms: self.deadline_at_ms,
            phase: self.phase,
        }
    }
}

impl PoolOpLease {
    pub const LEASE_DURATION: Duration = Duration::from_secs(5);
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl PoolOpLease {
    /// Build the successor lease for a new pool or lane operation.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lease_successor(previous, op_id, op_kind, owner_member, admitted_at_ms, r)))]
    pub fn successor(
        previous: Option<&Self>,
        op_id: String,
        op_kind: PoolOpKind,
        owner_member: String,
        admitted_at_ms: i64,
    ) -> Option<Self> {
        if op_id.is_empty() || owner_member.is_empty() {
            return None;
        }
        let previous_fence = match previous {
            Some(lease) if lease.op_id.as_str() == op_id.as_str() => return None,
            Some(lease) => lease.op_fence,
            None => 0,
        };
        let op_fence = next_signed_u64(previous_fence)?;
        let budget_ms = op_kind.budget_ms();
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
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lease_renewal(self, now_ms, r)))]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lease_takeover(self, owner_member, now_ms, r)))]
    pub fn take_over(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        if owner_member.is_empty() || owner_member.as_str() == self.owner_member.as_str() {
            return None;
        }
        self.advance_custody(owner_member, now_ms)
    }

    /// Reacquire expired custody for the same member while advancing the write fence.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lease_reacquire(self, now_ms, r)))]
    pub fn reacquire_expired(&self, now_ms: i64) -> Option<Self> {
        if now_ms < self.lease_until_ms || self.owner_member.is_empty() {
            return None;
        }
        self.advance_custody(self.owner_member.as_str().to_owned(), now_ms)
    }

    /// Advance custody and write fence for the member committing a staged lane promotion.
    /// Keeps `op_id` and `originating_fence()`, updates `owner_member`, increments `op_fence`,
    /// and refreshes `lease_until_ms` and `deadline_at_ms` from `now_ms`.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lease_promotion(self, owner_member, now_ms, r)))]
    pub fn advance_for_promotion(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        if owner_member.is_empty() {
            return None;
        }
        let budget_ms = PoolOpKind::PromoteCandidate.budget_ms();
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

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures custody_change(self, owner_member, now_ms, r)))]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures source_fence(self, r)))]
    pub fn originating_fence(&self) -> u64 {
        self.admitted_fence.unwrap_or(self.op_fence)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures lease_expiration(now_ms, r)))]
    fn lease_expiry(now_ms: i64) -> Option<i64> {
        now_ms.checked_add(5_000)
    }
}

impl PoolOpLease {
    /// Derive stable effect keys across renewals, takeovers, and retries.
    // formal: core — Convert the resource ID and feed the stable effect identity into the key tree. | warm_pool::lease::PoolOpLease::effect_identity
    pub fn effect_keys(&self, resource_id: impl Into<String>) -> DeterministicKeyTree {
        let (resource_id, operation_id, fence) = self.effect_identity(resource_id.into());
        DeterministicKeyTree::new(resource_id, operation_id, fence)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures effect_input(self, resource_id, r)))]
    fn effect_identity(&self, resource_id: String) -> (String, &str, u64) {
        (resource_id, self.op_id.as_str(), self.originating_fence())
    }
}

/// Short-lived unique latch bounding one in-flight pool claim until adoption or physical cleanup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures claim_lease_validation(self, r)))]
    pub fn validate(&self) -> Result<(), WarmPoolModelError> {
        require_sha256_hex(self.claim_key.as_str(), "claim_key")?;
        require_non_empty(self.pool_id.as_str(), "pool_id")?;
        require_non_empty(self.sandbox_id.as_str(), "sandbox_id")?;
        require_non_empty(self.owner_id.as_str(), "owner_id")?;
        require_non_empty(self.claim_name.as_str(), "claim_name")?;
        require_non_empty(self.op_id.as_str(), "op_id")?;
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
#[cfg_attr(verus_keep_ghost, verus_verify)]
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
#[cfg_attr(verus_keep_ghost, verus_verify)]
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

/// Custody action for a promotion, after checking the caller's captured fence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromotionLeaseAction<'a> {
    Keep(&'a PoolOpLease),
    TakeOver(&'a PoolOpLease),
    Start,
}

/// Why the captured promotion custody no longer matches the lane.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromotionLeaseRefusal {
    StaleFence,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures promotion_lease_action(current, expected_fence, owner, r)))]
pub fn select_promotion_lease<'a>(
    current: Option<&'a PoolOpLease>,
    expected_fence: Option<u64>,
    owner: &str,
) -> Result<PromotionLeaseAction<'a>, PromotionLeaseRefusal> {
    match (current, expected_fence) {
        (None, None) => Ok(PromotionLeaseAction::Start),
        (None, Some(_)) => Err(PromotionLeaseRefusal::Superseded),
        (Some(lease), Some(expected)) if lease.op_fence == expected => {
            if lease.owner_member.as_str() == owner {
                Ok(PromotionLeaseAction::Keep(lease))
            } else {
                Ok(PromotionLeaseAction::TakeOver(lease))
            }
        }
        (Some(_), _) => Err(PromotionLeaseRefusal::StaleFence),
    }
}

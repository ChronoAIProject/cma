//! The retained reason and timing that allow an account erasure step to be rechecked.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recheck_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ErasureFailureCode {
    Unavailable,
    RateLimited,
    PermissionDenied,
    Unsupported,
    InvalidResponse,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "kind", rename_all = "snake_case"))]
pub enum ErasureBlock {
    OwnerAuthorityUnavailable,
    /// Permanent bounded-input refusal; isolate the attributed cohort member.
    CapacityExceeded {
        class: String,
        limit: u64,
    },
    /// The attributed record requires repair of its ownership evidence.
    CorruptRecord {
        collection: String,
    },
    /// Retained reference refusal accepted when reading persisted receipts and events.
    RetainedReferencePending {
        collection: String,
    },
    /// A reference that requires identity redaction before account erasure can proceed.
    IdentityRedactionPending {
        collection: String,
    },
    RetirementArchiveHold {
        sandbox_id: String,
    },
    SandboxRetirementFailed {
        sandbox_id: String,
    },
    HomeNotFinal {
        sandbox_id: String,
    },
    ObjectStoreRefused {
        reason: ErasureFailureCode,
    },
    BillingSettlementPending,
    /// A name from the static erasure catalog, never caller-supplied text.
    UnsupportedResidue {
        collection: String,
    },
    /// Static residue class names supplied by the reconciler.
    ResidueFound {
        classes: Vec<String>,
    },
    /// The record engine needs operator intervention for the whole cohort,
    /// such as a missing or mismatched transaction drain qualification. A
    /// static reason name, never caller-supplied text.
    CohortInterventionRequired {
        reason: String,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BLOCKED_RECHECK_SECONDS: u64 = 15 * 60;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetirementObservation<'a> {
    Unread,
    Missing,
    Read {
        sandbox_id: &'a str,
        owner: &'a str,
        retired: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BlockedRecheck<'a> {
    KeepBlocked,
    ObserveRetirement { sandbox_id: &'a str, owner: &'a str },
    Defer,
    Rearm,
}

/// Decide which action a worker may take after reading the receipt and its block event.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures blocked_recheck_rule(reason, owner, blocked, unleased, blocked_at, ready_at, now, retirement, action),
))]
pub fn blocked_recheck<'a>(
    reason: Option<&'a ErasureBlock>,
    owner: Option<&'a str>,
    blocked: bool,
    unleased: bool,
    blocked_at: Option<u64>,
    ready_at: Option<u64>,
    now: u64,
    retirement: RetirementObservation<'_>,
) -> BlockedRecheck<'a> {
    let (Some(blocked_at), Some(ready_at)) = (blocked_at, ready_at) else {
        return BlockedRecheck::KeepBlocked;
    };
    if !blocked
        || !unleased
        || now < ready_at
        || !matches!(now.checked_sub(blocked_at), Some(age) if age >= BLOCKED_RECHECK_SECONDS)
    {
        return BlockedRecheck::KeepBlocked;
    }
    match reason {
        Some(
            ErasureBlock::BillingSettlementPending
            | ErasureBlock::HomeNotFinal { .. }
            | ErasureBlock::RetirementArchiveHold { .. }
            | ErasureBlock::ObjectStoreRefused {
                reason: ErasureFailureCode::Unavailable | ErasureFailureCode::RateLimited,
            },
        ) => BlockedRecheck::Rearm,
        Some(ErasureBlock::SandboxRetirementFailed { sandbox_id }) => match (owner, retirement) {
            (Some(owner), RetirementObservation::Unread) => BlockedRecheck::ObserveRetirement {
                sandbox_id: sandbox_id.as_str(),
                owner,
            },
            (
                Some(owner),
                RetirementObservation::Read {
                    sandbox_id: observed_sandbox,
                    owner: observed_owner,
                    retired: true,
                },
            ) if observed_sandbox == sandbox_id.as_str() && observed_owner == owner => {
                BlockedRecheck::Rearm
            }
            _ => BlockedRecheck::Defer,
        },
        _ => BlockedRecheck::KeepBlocked,
    }
}

/// Allow a claimed effect only while both clock values are valid and the lease is live.
#[cfg_attr(verus_keep_ghost, verus_spec(live =>
    ensures claim_effect_live_rule(expires, observed, live),
))]
pub fn claim_effect_is_live(expires: Option<u64>, observed: Option<u64>) -> bool {
    matches!((expires, observed), (Some(expires), Some(observed)) if expires > observed)
}

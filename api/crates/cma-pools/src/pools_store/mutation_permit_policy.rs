//! The exact admission frame for a provider mutation permit.

use cma_kit_mongo::integer::signed_value;

use crate::warm_pool::{PermitAdmission, PoolMutationPermit, WarmPoolStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("mutation_permit_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MutationPermitAdmission<'a> {
    pub pool_id: &'a str,
    pub operation: &'a str,
    pub owner: &'a str,
    pub fence: i64,
    pub minimum_lease_until_ms: i64,
    pub admitting_statuses: [&'static str; 3],
}

/// Rule — Admit only the named lease on Preparing, Active or Draining targets and retain its signed fence and saturated lease cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures mutation_permit_admission_rule(pool_id, operation, owner, lease_fence, now_ms, margin_ms, result),
))]
pub fn plan_mutation_permit_admission<'a>(
    pool_id: &'a str,
    operation: &'a str,
    owner: &'a str,
    lease_fence: u64,
    now_ms: i64,
    margin_ms: i64,
) -> Option<MutationPermitAdmission<'a>> {
    let fence = signed_value(lease_fence)?;
    let minimum_lease_until_ms = match now_ms.checked_add(margin_ms) {
        Some(value) => value,
        None if margin_ms < 0 => i64::MIN,
        None => i64::MAX,
    };
    Some(MutationPermitAdmission {
        pool_id,
        operation,
        owner,
        fence,
        minimum_lease_until_ms,
        admitting_statuses: [
            WarmPoolStatus::Preparing.as_str(),
            WarmPoolStatus::Active.as_str(),
            WarmPoolStatus::Draining.as_str(),
        ],
    })
}

/// Rule — Report the exact permit read after a missed write, or refuse when none remains.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pending_mutation_permit_rule(pending, result),
))]
pub fn pending_mutation_permit(pending: Option<PoolMutationPermit>) -> PermitAdmission {
    match pending {
        Some(permit) => PermitAdmission::Pending(permit),
        None => PermitAdmission::Refused,
    }
}

/// Rule — A stored permit replica count must fit in an unsigned 32-bit count.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures mutation_permit_replicas_rule(stored, result),
))]
pub fn mutation_permit_replicas(stored: i64) -> Option<u32> {
    if stored >= 0 && stored <= u32::MAX as i64 {
        Some(stored as u32)
    } else {
        None
    }
}

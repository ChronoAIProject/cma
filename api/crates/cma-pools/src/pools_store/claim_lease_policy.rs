//! Lookup frames for the claim lease of a prepared reservation.

use cma_kit_mongo::integer::signed_value;

use crate::predecessor_retirement::PredecessorGuard;
use crate::warm_pool::SYSTEM_WARM_POOL_OWNER_ID;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("claim_lease_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolClaimLeaseIdentity<'a> {
    pub claim_key: &'a str,
    pub pool_id: &'a str,
    pub sandbox_id: &'a str,
    pub owner_id: &'a str,
    pub claim_name: &'a str,
    pub op_id: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolClaimLeaseLookup<'a> {
    pub identity: PoolClaimLeaseIdentity<'a>,
    pub fence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredecessorClaimLeaseLookup<'a> {
    Exact(PoolClaimLeaseLookup<'a>),
    ClaimKey(&'a str),
    Skip,
}

/// A qualified stored lease must carry every field of the requested identity.
/// Rule — Require the same claim, pool, Sandbox, owner, provider name, operation and positive integer fence.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures pool_claim_lease_matches_rule(expected, observed, matches),
))]
pub fn pool_claim_lease_matches(
    expected: &PoolClaimLeaseLookup<'_>,
    observed: &PoolClaimLeaseLookup<'_>,
) -> bool {
    observed.fence > 0
        && expected.identity.claim_key == observed.identity.claim_key
        && expected.identity.pool_id == observed.identity.pool_id
        && expected.identity.sandbox_id == observed.identity.sandbox_id
        && expected.identity.owner_id == observed.identity.owner_id
        && expected.identity.claim_name == observed.identity.claim_name
        && expected.identity.op_id == observed.identity.op_id
        && expected.fence == observed.fence
}

/// Rule — Keep every prepared-refill identity, use the system owner, and refuse fences outside the BSON signed range.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepared_pool_claim_lease_rule(claim_key, pool_id, sandbox_id, claim_name, op_id, fence, result),
))]
pub fn plan_prepared_pool_claim_lease<'a>(
    claim_key: &'a str,
    pool_id: &'a str,
    sandbox_id: &'a str,
    claim_name: &'a str,
    op_id: &'a str,
    fence: u64,
) -> Option<PoolClaimLeaseLookup<'a>> {
    Some(PoolClaimLeaseLookup {
        identity: PoolClaimLeaseIdentity {
            claim_key,
            pool_id,
            sandbox_id,
            owner_id: SYSTEM_WARM_POOL_OWNER_ID,
            claim_name,
            op_id,
        },
        fence: signed_value(fence)?,
    })
}

/// Rule — An open predecessor guard needs the exact original lease at fence one. A settled guard checks for any remaining lease of its claim. An ended guard does not read the lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures predecessor_claim_lease_rule(guard, identity, result),
))]
pub fn plan_predecessor_claim_lease(
    guard: PredecessorGuard,
    identity: PoolClaimLeaseIdentity<'_>,
) -> PredecessorClaimLeaseLookup<'_> {
    match guard {
        PredecessorGuard::Open => {
            PredecessorClaimLeaseLookup::Exact(PoolClaimLeaseLookup { identity, fence: 1 })
        }
        PredecessorGuard::Settled => PredecessorClaimLeaseLookup::ClaimKey(identity.claim_key),
        PredecessorGuard::Ended => PredecessorClaimLeaseLookup::Skip,
    }
}

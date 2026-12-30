//! Query inputs and fencing rules for the Agent Access request collection.

use cma_kit_mongo::integer::signed_value;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("query_rules_spec.rs");

/// Stored phase spellings used by admission and worker discovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ACTIVE: [&str; 8] = [
    "pending",
    "connecting",
    "waiting_quiet",
    "updating",
    "pausing",
    "granting",
    "reviving",
    "notifying",
];

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveLease<'a> {
    pub id: &'a str,
    pub lease_id: &'a str,
    pub token: &'a str,
    pub holder: &'a str,
    pub schema: i64,
    pub after: i64,
    pub comparison: &'static str,
}

// Rule — Bind the same request on both keys and require the exact lease to expire strictly after the sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_live_lease_query_rule(id, token, holder, now, schema, result)))]
pub fn live_lease<'a>(
    id: &'a str,
    token: &'a str,
    holder: &'a str,
    now: i64,
    schema: i64,
) -> LiveLease<'a> {
    LiveLease {
        id,
        lease_id: id,
        token,
        holder,
        schema,
        after: now,
        comparison: "$gt",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimLease {
    Missing(&'static str),
    Expired(&'static str, &'static str, i64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Claimable<'a> {
    pub phases: [&'static str; 8],
    pub phase_membership: &'static str,
    pub retry_through: i64,
    pub lease_options: [ClaimLease; 2],
    pub pending_through: &'a str,
    pub pending: &'static str,
    pub pending_comparison: &'static str,
    pub cutoff_comparison: &'static str,
    pub conjunction: &'static str,
    pub alternative: &'static str,
}

// Rule — Admit active requests through the retry cutoff, limiting Pending by age, with no live lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_claimable_query_rule(now, pending_cutoff, result)))]
pub fn claimable(now: i64, pending_cutoff: &str) -> Claimable<'_> {
    Claimable {
        phases: ACTIVE,
        phase_membership: "$in",
        retry_through: now,
        lease_options: [
            ClaimLease::Missing("record.lease"),
            ClaimLease::Expired("record.lease.expires_at", "$lte", now),
        ],
        pending_through: pending_cutoff,
        pending: "pending",
        pending_comparison: "$ne",
        cutoff_comparison: "$lte",
        conjunction: "$and",
        alternative: "$or",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimOrder {
    pub retry: (&'static str, i32),
    pub creation: (&'static str, i32),
    pub identity: (&'static str, i32),
}

// Rule — Order retries, creation and identity ascending, in that precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_claim_order_query_rule(result)))]
pub fn claim_order() -> ClaimOrder {
    ClaimOrder {
        retry: ("record.retry_at", 1),
        creation: ("record.created_at", 1),
        identity: ("_id", 1),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Replacement<'a, L> {
    pub id: &'a str,
    pub schema: i64,
    pub revision: i64,
    pub lease: L,
}

// Rule — An exact revision must fit BSON; retain the request identity, schema and any live-lease fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_replacement_query_rule(id, revision, schema, lease, result)))]
pub fn replacement<L>(
    id: &str,
    revision: u64,
    schema: i64,
    lease: L,
) -> Option<Replacement<'_, L>> {
    Some(Replacement {
        id,
        schema,
        revision: signed_value(revision)?,
        lease,
    })
}

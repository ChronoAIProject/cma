//! Decide which member serves a read lease, when it is renewed and how long it may be used.

use cma_sandbox_domain::ownership::{Member, Membership};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_rules_spec.rs");

/// Renew an idle lease before it can end during peer admission (3s) or before
/// the first 1s refresh tick of a newly opened observer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RENEW_MARGIN_MS: i64 = 5_000;

/// The compared fields of one stored lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LeaseFacts<'a> {
    pub created_at: &'a str,
    pub instance_id: &'a str,
    pub expires: i64,
}

/// Why a lease cannot serve this read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseRefusal {
    Incarnation,
    Member,
    Expired,
}

/// The serving member and the time that the lease may still be used.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Serving {
    pub member: usize,
    pub remaining_ms: u64,
}

// Rule — Only a live member of this name that is not draining serves reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_member_rule(member, instance, now_ms, result)))]
pub fn member_serves(member: &Member, instance: &str, now_ms: i64) -> bool {
    member.instance_id.as_str() == instance && member.is_live(now_ms) && !member.draining
}

// Rule — Select the first member that serves reads, or none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures serving_member_rule(membership, instance, result)))]
pub fn serving_index(instance: &str, membership: &Membership) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= membership.members@.len(),
            forall |i: int| 0 <= i < index ==> !observation_member(#[trigger] &membership.members@[i], instance, membership.now_ms),
        decreases membership.members@.len() - index,
    ))]
    while index < membership.members.len() {
        if member_serves(&membership.members[index], instance, membership.now_ms) {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — Renew a lease that ends in less than five seconds, but only while its member serves reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_renewal_rule(lease, membership, result)))]
pub fn renewal_due(lease: &LeaseFacts<'_>, membership: &Membership) -> bool {
    let left = lease.expires as i128 - membership.now_ms as i128;
    left < RENEW_MARGIN_MS as i128 && serving_index(lease.instance_id, membership).is_some()
}

// Rule — Refuse another incarnation first, then a missing member, then an ended lease; otherwise serve until the earlier end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_destination_rule(lease, created_at, membership, result)))]
pub fn lease_destination(
    lease: &LeaseFacts<'_>,
    created_at: &str,
    membership: &Membership,
) -> Result<Serving, LeaseRefusal> {
    if lease.created_at != created_at {
        return Err(LeaseRefusal::Incarnation);
    }
    let Some(member) = serving_index(lease.instance_id, membership) else {
        return Err(LeaseRefusal::Member);
    };
    let ends = membership.members[member].expires_at_ms;
    let until = if lease.expires <= ends {
        lease.expires
    } else {
        ends
    };
    let remaining = until as i128 - membership.now_ms as i128;
    if remaining <= 0 {
        return Err(LeaseRefusal::Expired);
    }
    let remaining_ms = if remaining > i64::MAX as i128 {
        i64::MAX as u64
    } else {
        remaining as u64
    };
    Ok(Serving {
        member,
        remaining_ms,
    })
}

// Rule — A handoff ends only this observer's own leases of the Agents that moved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures moved_observer_rule(holder, own, moved, result)))]
pub fn moved_observer(holder: &str, own: &str, moved: bool) -> bool {
    holder == own && moved
}

// Rule — An extended lease ends at least one renewal period after the server wrote it.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures observation_extension_rule(expires, now, duration, live)))]
pub fn extension_live(expires: i64, now: i64, duration: i64) -> bool {
    expires as i128 >= now as i128 + duration as i128
}

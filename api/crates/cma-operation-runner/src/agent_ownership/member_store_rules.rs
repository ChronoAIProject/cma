//! Decide what a stored member row, a heartbeat reply and its readback prove.

use super::{heartbeat_diagnostics::MONGO_MAX_TIME_MS_EXPIRED, HEARTBEAT_INTERVAL_MS};
use cma_sandbox_domain::ownership::PROTOCOL_VERSION;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("member_store_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HEARTBEAT_RESPONSE_MARGIN_MS: u128 = 250;

/// What a heartbeat does with its member row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberChange {
    Renew,
    Withdraw,
}

/// Rule — A draining member is withdrawn together with its owners. Any other heartbeat only renews the member's lease.
#[cfg_attr(verus_keep_ghost, verus_spec(change => ensures member_change_result(draining, change)))]
pub fn member_change(draining: bool) -> MemberChange {
    if draining {
        MemberChange::Withdraw
    } else {
        MemberChange::Renew
    }
}

/// What the majority view proves about a renewed member.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalProof {
    Confirmed,
    Gone,
    Unproved,
}

/// The post-image in a heartbeat reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatValue<'a> {
    Null,
    Member(&'a str),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatMatch {
    Miss,
    Applied,
    Unexpected,
}

/// How a member view treats a row that it cannot read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnreadableMember {
    Refuse,
    Incompatible,
    Hold,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberExpiry {
    WrongMember,
    Incompatible,
    Live,
    Expired,
}

/// Rule — A heartbeat write gets the whole milliseconds that remain after the response margin. Without a positive number of them it is not sent.
#[cfg_attr(verus_keep_ghost, verus_spec(budget => ensures heartbeat_budget_result(remaining_ms, budget)))]
pub fn heartbeat_budget_ms(remaining_ms: u128) -> Option<i64> {
    if remaining_ms <= HEARTBEAT_RESPONSE_MARGIN_MS {
        return None;
    }
    let budget = remaining_ms - HEARTBEAT_RESPONSE_MARGIN_MS;
    if budget <= i64::MAX as u128 {
        Some(budget as i64)
    } else {
        None
    }
}

/// Rule — A heartbeat read lasts at most one heartbeat interval and needs at least one whole millisecond.
#[cfg_attr(verus_keep_ghost, verus_spec(budget => ensures heartbeat_read_result(remaining_ns, budget)))]
pub fn heartbeat_read_ns(remaining_ns: u128) -> Option<u64> {
    let longest_ns = HEARTBEAT_INTERVAL_MS * 1_000_000;
    if remaining_ns < 1_000_000 {
        None
    } else if remaining_ns < longest_ns as u128 {
        Some(remaining_ns as u64)
    } else {
        Some(longest_ns)
    }
}

/// Rule — A write whose majority was not confirmed in time is read back only if the reply names this member, its new expiry and an operation time, and carries no error label.
#[cfg_attr(verus_keep_ghost, verus_spec(expiry => ensures readback_expiry_result(concern_code, labelled, ordered_at, member, instance, expires_at_ms, expiry)))]
pub fn readback_expiry(
    concern_code: Option<i32>,
    labelled: bool,
    ordered_at: Option<u32>,
    member: Option<&str>,
    instance: &str,
    expires_at_ms: Option<i64>,
) -> Option<i64> {
    match (concern_code, member, ordered_at) {
        (Some(code), Some(member), Some(_))
            if code == MONGO_MAX_TIME_MS_EXPIRED && !labelled && member == instance =>
        {
            expires_at_ms
        }
        _ => None,
    }
}

/// Rule — A readback confirms a renewal only for a live, undrained member with the exact written expiry and with more lease left than the read has taken.
#[cfg_attr(verus_keep_ghost, verus_spec(proof => ensures renewal_proof_result(member, now_ms, written_ms, read_ms, proof)))]
pub fn renewal_proof(
    member: Option<(bool, i64)>,
    now_ms: i64,
    written_ms: i64,
    read_ms: u128,
) -> RenewalProof {
    match member {
        Some((false, expires_at_ms)) if expires_at_ms > now_ms => {
            if expires_at_ms == written_ms
                && (written_ms as i128 - now_ms as i128) as u128 > read_ms
            {
                RenewalProof::Confirmed
            } else {
                RenewalProof::Unproved
            }
        }
        _ => RenewalProof::Gone,
    }
}

/// Rule — A heartbeat applied only to the member that its post-image names. A null post-image is a miss, and anything else is no reply to this heartbeat.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures heartbeat_match_result(value, instance, found)))]
pub fn heartbeat_match(value: HeartbeatValue<'_>, instance: &str) -> HeartbeatMatch {
    match value {
        HeartbeatValue::Null => HeartbeatMatch::Miss,
        HeartbeatValue::Member(member) if member == instance => HeartbeatMatch::Applied,
        _ => HeartbeatMatch::Unexpected,
    }
}

/// Rule — Only the store's own time limit proves that a failed heartbeat command has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures heartbeat_ended_result(command_code, ended)))]
pub fn heartbeat_has_ended(command_code: Option<i32>) -> bool {
    match command_code {
        Some(code) => code == MONGO_MAX_TIME_MS_EXPIRED,
        None => false,
    }
}

/// Rule — A registered member serves only while its row is live and not draining.
#[cfg_attr(verus_keep_ghost, verus_spec(serves => ensures member_serves_result(draining, expires_at_ms, now_ms, serves)))]
pub fn member_serves(draining: bool, expires_at_ms: i64, now_ms: i64) -> bool {
    !draining && expires_at_ms > now_ms
}

/// Rule — An unreadable member row is held back only under containment, and only if its protocol is absent or current. Another protocol still stops the whole view.
#[cfg_attr(verus_keep_ghost, verus_spec(treated => ensures unreadable_member_result(contained, protocol, treated)))]
pub fn unreadable_member(contained: bool, protocol: Option<i64>) -> UnreadableMember {
    if !contained {
        return UnreadableMember::Refuse;
    }
    match protocol {
        Some(version) if version != PROTOCOL_VERSION as i64 => UnreadableMember::Incompatible,
        _ => UnreadableMember::Hold,
    }
}

/// Rule — An expiry is proved only for the requested member on the current protocol and only once the server's time has reached it.
#[cfg_attr(verus_keep_ghost, verus_spec(expiry => ensures member_expiry_result(requested, stored, protocol, expires_at_ms, now_ms, expiry)))]
pub fn member_expiry(
    requested: &str,
    stored: &str,
    protocol: u32,
    expires_at_ms: i64,
    now_ms: i64,
) -> MemberExpiry {
    if stored != requested {
        MemberExpiry::WrongMember
    } else if protocol != PROTOCOL_VERSION {
        MemberExpiry::Incompatible
    } else if expires_at_ms > now_ms {
        MemberExpiry::Live
    } else {
        MemberExpiry::Expired
    }
}

/// Rule — A live lease has a positive remaining time. Anything else is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures live_remaining_result(remaining_ms, left)))]
pub fn live_remaining_ms(remaining_ms: i64) -> Option<u64> {
    if remaining_ms > 0 {
        Some(remaining_ms as u64)
    } else {
        None
    }
}

/// Rule — An owner's lease lasts no longer than the lease of its member.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures owned_lease_result(member_ms, owner_ms, left)))]
pub fn owned_lease_ms(member_ms: u64, owner_ms: u64) -> u64 {
    if member_ms < owner_ms {
        member_ms
    } else {
        owner_ms
    }
}

/// Rule — A heartbeat write keeps its own cutoff only if that is not later than the cutoff of the whole call.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures write_first_result(write_ns, call_ns, first)))]
pub fn write_ends_first(write_ns: i128, call_ns: i128) -> bool {
    write_ns <= call_ns
}

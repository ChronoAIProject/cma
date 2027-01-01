//! Decide which member may claim a due skill installation, which rows are due and how one claim attempt ends.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The member that asks for work, beside the member that this process is.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimMember<'a> {
    pub protocol: u32,
    pub member: &'a str,
    /// The name holds nothing but white space.
    pub blank: bool,
    pub local: Option<&'a str>,
}

/// What a page request reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DueRead {
    InvalidPage,
    Nothing,
    Rows,
}

/// The shard number as it is stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredShard {
    Int32(i32),
    Int64(i64),
    Other,
}

/// One row that the due query found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct DueRow<'a> {
    pub agent: &'a [u8],
    pub sandbox: &'a [u8],
    pub stored_shard: StoredShard,
    /// The shard that belongs to the Sandbox, and whether the member serves it.
    pub shard: u16,
    pub served: bool,
    /// Whether a lease that had to be read could be read.
    pub lease: Option<bool>,
}

/// The ownership that the running task holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HeldAuthority<'a> {
    pub current: bool,
    pub member: &'a str,
    pub protocol: u32,
    pub agent: &'a str,
    /// The Agent and the Sandbox that the authority is placed on.
    pub placed: Option<(&'a str, &'a str)>,
}

/// Under which owner a claim writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimOwner {
    Refused,
    Unowned,
    Epoch(u64),
}

/// An error of a claim transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimError<D, E> {
    Domain(D),
    Driver(E),
}

/// Why a claim attempt leaves its transaction without a commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimLeave<D, E> {
    Again,
    Unclaimed,
    Refused(D),
    Failed(E),
}

/// The reply to the commit of a claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimReply<E> {
    Committed,
    Retry,
    Failed(E),
    Unknown(E),
}

/// The end of a claim attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimEnd<A, E> {
    Claimed(A),
    Again,
    Failed(E),
}

// Rule — Only a named member of the present protocol may claim. The mark of an unclaimed startup is no member, and a process claims only for itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_member_rule(*asks, protocol, unclaimed, result)))]
pub fn member_accepted(asks: &ClaimMember<'_>, protocol: u32, unclaimed: &str) -> bool {
    asks.protocol == protocol
        && !asks.blank
        && asks.member != unclaimed
        && match asks.local {
            Some(local) => local == asks.member,
            None => true,
        }
}

// Rule — A page asks for one row up to the greatest page. An unaccepted member and a member without buckets read nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_due_read_rule(limit, greatest, accepted, buckets, result)))]
pub fn due_read(limit: u16, greatest: u16, accepted: bool, buckets: usize) -> DueRead {
    if limit == 0 || limit > greatest {
        DueRead::InvalidPage
    } else if !accepted || buckets == 0 {
        DueRead::Nothing
    } else {
        DueRead::Rows
    }
}

// Rule — A stored lease must be readable when it holds more than its fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_lease_read_rule(fields, result)))]
pub fn lease_must_read(fields: usize) -> bool {
    fields > 1
}

// Rule — A due row names its Agent and its Sandbox, stands in the shard of that Sandbox, is served by the member and has no unreadable lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_due_row_rule(*row, result)))]
pub fn due_row(row: &DueRow<'_>) -> bool {
    let same_shard = match row.stored_shard {
        StoredShard::Int32(stored) => stored == row.shard as i32,
        StoredShard::Int64(stored) => stored == row.shard as i64,
        StoredShard::Other => false,
    };
    let readable = match row.lease {
        Some(readable) => readable,
        None => true,
    };
    row.agent.len() > 0 && row.sandbox.len() > 0 && row.served && same_shard && readable
}

// Rule — A page ends when it holds the requested number of rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_page_full_rule(found, limit, result)))]
pub fn page_full(found: usize, limit: u16) -> bool {
    found == limit as usize
}

// Rule — A claim needs an accepted member, a candidate of its scope and a lease of at least one second.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_claim_starts_rule(accepted, in_scope, lease_seconds, result)))]
pub fn claim_starts(accepted: bool, in_scope: bool, lease_seconds: u64) -> bool {
    accepted && in_scope && lease_seconds != 0
}

// Rule — An authority covers a claim when it is current, belongs to this member and protocol, and is placed on exactly this Agent and Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_authority_rule(*held, member, protocol, agent, sandbox, result)))]
pub fn authority_covers(
    held: &HeldAuthority<'_>,
    member: &str,
    protocol: u32,
    agent: &str,
    sandbox: &str,
) -> bool {
    held.current
        && held.member == member
        && held.protocol == protocol
        && held.agent == agent
        && match held.placed {
            Some((placed_agent, placed_sandbox)) => {
                placed_agent == agent && placed_sandbox == sandbox
            }
            None => false,
        }
}

// Rule — Where Agents have owners, a claim writes under the epoch of its authority and is refused without one. Elsewhere it has no epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_owner_rule(owned, epoch, result)))]
pub fn claim_owner(owned: bool, epoch: Option<u64>) -> ClaimOwner {
    if !owned {
        return ClaimOwner::Unowned;
    }
    match epoch {
        Some(epoch) => ClaimOwner::Epoch(epoch),
        None => ClaimOwner::Refused,
    }
}

// Rule — The row that is read again must still be the candidate, free of an operation lease and due.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_still_due_rule(read, candidate, leased, due, result)))]
pub fn still_due(read: (&str, &str), candidate: (&str, &str), leased: bool, due: bool) -> bool {
    read.0 == candidate.0 && read.1 == candidate.1 && !leased && due
}

// Rule — A claim ends its whole lease time after the server time, and only when that time can be stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_claim_expiry_rule(server_ms, lease_ms, result)))]
pub fn claim_expiry(server_ms: i64, lease_ms: u128) -> Option<i64> {
    if lease_ms > i64::MAX as u128 {
        return None;
    }
    server_ms.checked_add(lease_ms as i64)
}

// Rule — A driver error that has passed by itself runs the attempt again; every other driver error is reported.
#[cfg_attr(verus_keep_ghost, verus_spec(leave =>
    requires transient.requires((&error,)),
        forall |yes: bool| !(#[trigger] transient.ensures((&error,), yes) && transient.ensures((&error,), !yes)),
    ensures skill_driver_error_rule(error, transient, leave),
))]
pub fn driver_leave<D, E, F: Fn(&E) -> bool>(error: E, transient: F) -> ClaimLeave<D, E> {
    if transient(&error) {
        ClaimLeave::Again
    } else {
        ClaimLeave::Failed(error)
    }
}

// Rule — A claimed skill is committed. A row that is no longer due and a conflict leave the skill unclaimed, and every other refusal is reported.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires skill_step_known(outcome, conflict, transient),
        outcome matches Err(ClaimError::Domain(refusal)) ==> (forall |yes: bool| !(#[trigger] conflict.ensures((&refusal,), yes) && conflict.ensures((&refusal,), !yes))),
        outcome matches Err(ClaimError::Driver(error)) ==> (forall |yes: bool| !(#[trigger] transient.ensures((&error,), yes) && transient.ensures((&error,), !yes))),
    ensures skill_claim_step_rule(outcome, conflict, transient, step),
))]
pub fn claim_step<A, D, E, G: Fn(&D) -> bool, F: Fn(&E) -> bool>(
    outcome: Result<Option<A>, ClaimError<D, E>>,
    conflict: G,
    transient: F,
) -> Result<A, ClaimLeave<D, E>> {
    match outcome {
        Ok(Some(claimed)) => Ok(claimed),
        Ok(None) => Err(ClaimLeave::Unclaimed),
        Err(ClaimError::Domain(refusal)) => {
            if conflict(&refusal) {
                Err(ClaimLeave::Unclaimed)
            } else {
                Err(ClaimLeave::Refused(refusal))
            }
        }
        Err(ClaimError::Driver(error)) => Err(driver_leave(error, transient)),
    }
}

// Rule — Only a confirmed commit returns the claimed skill. A refused commit that may run again does, and an unknown one is reported.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures skill_claim_end_rule(claimed, reply, end)))]
pub fn claim_end<A, E>(claimed: A, reply: ClaimReply<E>) -> ClaimEnd<A, E> {
    match reply {
        ClaimReply::Committed => ClaimEnd::Claimed(claimed),
        ClaimReply::Retry => ClaimEnd::Again,
        ClaimReply::Failed(error) => ClaimEnd::Failed(error),
        ClaimReply::Unknown(error) => ClaimEnd::Failed(error),
    }
}

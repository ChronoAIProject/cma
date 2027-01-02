//! Decide whether a claimed startup still holds its stored lease, and what its renewal writes.
use super::{ActiveOpLease, MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_custody_spec.rs");

/// What a claimed startup asks of its stored lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum CustodyRequest<'a> {
    /// Read the lease while the startup runs.
    Read,
    /// Read the lease to clean up, also after the deadline.
    Recover,
    /// Renew exactly this lease.
    Renew(&'a ActiveOpLease),
}

/// What a store answers to the claim of a startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupCustody {
    Refused,
    /// The stored lease stands. Nothing is written.
    Held,
    /// The store writes this lease in place of the stored one.
    Renewed(ActiveOpLease),
}

// Rule — A startup is held only by the stored Start with the operation, fence, original fence, member, phase and deadline of its claim, before its lease ends. Only a read for recovery ignores the deadline and the phase. Only the exact incumbent, with the same end, renews.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures startup_lease_rule(claimed, stored, request, now_ms, custody)))]
pub fn startup_custody(
    claimed: &ActiveOpLease,
    stored: Option<&ActiveOpLease>,
    request: CustodyRequest<'_>,
    now_ms: i64,
) -> StartupCustody {
    let Some(stored) = stored else {
        return StartupCustody::Refused;
    };
    let recovery = matches!(request, CustodyRequest::Recover);
    if !same_start(claimed, stored) || !start_is_live(stored, recovery, now_ms) {
        return StartupCustody::Refused;
    }
    let CustodyRequest::Renew(incumbent) = request else {
        return StartupCustody::Held;
    };
    if !same_lease(incumbent, stored) {
        return StartupCustody::Refused;
    }
    match stored.renew(now_ms) {
        Some(renewed) => StartupCustody::Renewed(renewed),
        None => StartupCustody::Refused,
    }
}

// Rule — A renewal is never judged as a recovery. Without an incumbent the startup only reads, for its recovery when that was asked.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures custody_request_rule(incumbent, recovery, request)))]
pub fn custody_request(incumbent: Option<&ActiveOpLease>, recovery: bool) -> CustodyRequest<'_> {
    match incumbent {
        Some(incumbent) => CustodyRequest::Renew(incumbent),
        None if recovery => CustodyRequest::Recover,
        None => CustodyRequest::Read,
    }
}

// Rule — A stored lease belongs to the claim of a Start when every field but its end is the claimed one. The original fence counts, not how it is stored.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_start_rule(claimed, stored, same)))]
pub fn same_start(claimed: &ActiveOpLease, stored: &ActiveOpLease) -> bool {
    matches!(claimed.op_kind, MajorOpKind::StartAgent)
        && matches!(stored.op_kind, MajorOpKind::StartAgent)
        && stored.op_id.as_str() == claimed.op_id.as_str()
        && stored.op_fence == claimed.op_fence
        && stored.originating_fence() == claimed.originating_fence()
        && stored.owner_member.as_str() == claimed.owner_member.as_str()
        && stored.phase as u8 == claimed.phase as u8
        && stored.deadline_at_ms == claimed.deadline_at_ms
}

// Rule — The end of a lease and the deadline of a running Start must be later than now. Equal is too late.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures start_is_live_rule(stored, recovery, now_ms, live)))]
pub fn start_is_live(stored: &ActiveOpLease, recovery: bool, now_ms: i64) -> bool {
    let running = matches!(stored.phase, OpExecPhase::Executing) && now_ms < stored.deadline_at_ms;
    now_ms < stored.lease_until_ms && (recovery || running)
}

// Rule — Two leases are the same only when all eight stored fields are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_lease_rule(left, right, same)))]
pub fn same_lease(left: &ActiveOpLease, right: &ActiveOpLease) -> bool {
    left.lease_until_ms == right.lease_until_ms && right.renews(left)
}

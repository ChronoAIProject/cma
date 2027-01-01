//! Decide who may claim an Agent lifecycle operation, and which stored one answers a repeated request.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A claim can be taken over only when its fence is positive and its token is written from its own holder and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures lifecycle_takeover_claim_rule(fence, token, expected, names)))]
pub fn takeover_claim(fence: i64, token: &str, expected: &str) -> bool {
    fence > 0 && token == expected
}

// Rule — A token holds an operation only when it is a claim, is stored unchanged, and names the stored holder and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures lifecycle_held_rule(named, same_token, stored, held)))]
pub fn claim_held(
    named: Option<(&str, i64)>,
    same_token: bool,
    stored: Option<(&str, i64)>,
) -> bool {
    match (named, stored) {
        (Some((holder, fence)), Some((stored_holder, stored_fence))) => {
            same_token && stored_holder == holder && stored_fence == fence
        }
        _ => false,
    }
}

// Rule — An outer claim is sealed only when exactly its operation was written.
#[cfg_attr(verus_keep_ghost, verus_spec(sealed => ensures lifecycle_sealed_rule(matched, sealed)))]
pub fn claim_sealed(matched: u64) -> bool {
    matched == 1
}

/// The operations that one scan may claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimScope {
    /// Waiting for a connection of the user.
    Connection,
    /// Queued, or held by a claim that has ended.
    Work,
}

// Rule — The scan for connections claims only operations that wait for one; every other scan claims open work.
#[cfg_attr(verus_keep_ghost, verus_spec(scope => ensures lifecycle_scope_rule(connection_wait, scope)))]
pub fn claim_scope(connection_wait: bool) -> ClaimScope {
    if connection_wait {
        ClaimScope::Connection
    } else {
        ClaimScope::Work
    }
}

// Rule — The search for lost claims goes on only while a holder is left.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures lifecycle_holders_rule(holders, left)))]
pub fn holders_left(holders: usize) -> bool {
    holders > 0
}

// Rule — A member never takes a claim over from itself, nor one whose fence cannot be counted up.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures lifecycle_takeover_rule(holder, successor, fence, allowed)))]
pub fn takeover_allowed(holder: &str, successor: &str, fence: i64) -> bool {
    holder != successor && fence != i64::MAX
}

// Rule — A takeover is counted as applied only when it wrote the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures lifecycle_outcome_rule(claimed, outcome)))]
pub fn takeover_outcome(claimed: bool) -> &'static str {
    if claimed {
        "applied"
    } else {
        "superseded"
    }
}

// Rule — Only a named member may hold a claim.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures lifecycle_member_rule(bytes, named)))]
pub fn claim_member(bytes: usize) -> bool {
    bytes > 0
}

/// Where the next fence is counted from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceSource {
    /// The fence of the claim that is replaced.
    Exact(i64),
    /// The larger one of the stored fence and the stored attempts.
    Imported,
}

// Rule — A takeover counts from the fence that it compared; any other claim counts from what the server stores.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures lifecycle_fence_rule(fence, source)))]
pub fn fence_source(fence: Option<i64>) -> FenceSource {
    match fence {
        Some(fence) => FenceSource::Exact(fence),
        None => FenceSource::Imported,
    }
}

// Rule — Only an operation of the current schema version is read.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures lifecycle_version_rule(version, current)))]
pub fn operation_version(version: i64) -> bool {
    version == 1
}

// Rule — A stored operation answers a request only when both digests are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures lifecycle_request_rule(saved, requested, same)))]
pub fn same_request(saved: &str, requested: &str) -> bool {
    saved == requested
}

/// No operation is visible for a scope that another request has won.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotVisible;

// Rule — The loser answers with the winner that it read, and is refused while there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures lifecycle_winner_rule(found, answer)))]
pub fn visible_winner<R>(found: Option<R>) -> Result<R, NotVisible> {
    match found {
        Some(winner) => Ok(winner),
        None => Err(NotVisible),
    }
}

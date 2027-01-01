//! When a purge may erase the retained title effect of an Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_title_state::mutation::rules::title_claim_millis;

#[cfg(verus_keep_ghost)]
include!("purge_rules_spec.rs");

/// What one Agent row retains about its automatic title request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlePurgeCustody<T> {
    Legacy,
    Ready,
    LegacyUnknown,
    /// A request with the answer that it has, if any, and the deadline of its claim.
    Retained {
        result: Option<T>,
        expires: u64,
    },
}

/// What a purge must check before it erases that custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlePurgeRoute {
    Skip,
    VerifyProvenance,
    CheckDeadline(u64),
}

// Rule — A retained result or an old unresolved request needs its permanent identity. A request without a result must also reach its own deadline first.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures title_purge_route_rule(custody, route)))]
pub fn title_purge_route<T>(custody: TitlePurgeCustody<T>) -> TitlePurgeRoute {
    match custody {
        TitlePurgeCustody::Legacy | TitlePurgeCustody::Ready => TitlePurgeRoute::Skip,
        TitlePurgeCustody::LegacyUnknown
        | TitlePurgeCustody::Retained {
            result: Some(_), ..
        } => TitlePurgeRoute::VerifyProvenance,
        TitlePurgeCustody::Retained {
            result: None,
            expires,
        } => TitlePurgeRoute::CheckDeadline(expires),
    }
}

// Rule — The retained deadline must fit the signed milliseconds of MongoDB.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures title_purge_deadline_rule(expires, deadline)))]
pub fn title_purge_deadline(expires: u64) -> Option<i64> {
    title_claim_millis(expires as u128)
}

// Rule — A pending request has expired when the time of the primary reaches its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(elapsed => ensures title_purge_elapsed_rule(now, deadline, elapsed)))]
pub fn title_purge_elapsed(now: i64, deadline: i64) -> bool {
    now >= deadline
}

/// What the permanent creation row says about the identity of an Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TitlePurgeIdentity<E> {
    Kept,
    Missing,
    Unreadable(E),
}

// Rule — Only a creation row that exists and reads without an error keeps the identity.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures title_purge_identity_rule(row, identity)))]
pub fn title_purge_identity<E>(row: Option<Result<(), E>>) -> TitlePurgeIdentity<E> {
    match row {
        None => TitlePurgeIdentity::Missing,
        Some(Ok(())) => TitlePurgeIdentity::Kept,
        Some(Err(error)) => TitlePurgeIdentity::Unreadable(error),
    }
}

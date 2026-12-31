//! Durable evidence requirements for closing outstanding compensation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_finality_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimUidFinality {
    Confirmed,
    Missing,
    Mismatch,
    RequireSendFinality,
}

// Rule — A recorded Claim POST requires its exact observed UID. Without a recorded UID, bare absence still requires durable send finality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_claim_uid_finality_rule(recorded, observed, result)))]
pub fn pool_claim_uid_finality(recorded: Option<&str>, observed: Option<&str>) -> ClaimUidFinality {
    match (recorded, observed) {
        (Some(expected), Some(uid)) if expected == uid => ClaimUidFinality::Confirmed,
        (Some(_), Some(_)) => ClaimUidFinality::Mismatch,
        (Some(_), None) => ClaimUidFinality::Missing,
        (None, Some(_)) => ClaimUidFinality::Confirmed,
        (None, None) => ClaimUidFinality::RequireSendFinality,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolSendFinality {
    Confirmed,
    CheckUnsentJournal,
    Defer,
}

// Rule — An executing original send forbids bare absence settlement even if a refusal is recorded. An unsent journal still needs the guarded write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_send_finality_rule(executing, refused, has_post, result)))]
pub fn pool_send_finality(executing: bool, refused: bool, has_post: bool) -> PoolSendFinality {
    if executing {
        PoolSendFinality::Defer
    } else if refused {
        PoolSendFinality::Confirmed
    } else if has_post {
        PoolSendFinality::Defer
    } else {
        PoolSendFinality::CheckUnsentJournal
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchTarget {
    Active,
    Revoked,
    Exhausted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchTargetEvidence {
    Open,
    Closed,
    OutstandingKeys,
    MissingRevokedKeys,
    ExhaustedWithKeys,
}

// Rule — Closed targets retain no observed active keys. Revocation requires revoked IDs and exhaustion forbids them.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_target_evidence_rule(status, observed, revoked, result)))]
pub fn watch_target_evidence(
    status: WatchTarget,
    observed: usize,
    revoked: usize,
) -> WatchTargetEvidence {
    if matches!(status, WatchTarget::Active) {
        WatchTargetEvidence::Open
    } else if observed != 0 {
        WatchTargetEvidence::OutstandingKeys
    } else {
        match status {
            WatchTarget::Revoked if revoked == 0 => WatchTargetEvidence::MissingRevokedKeys,
            WatchTarget::Exhausted if revoked != 0 => WatchTargetEvidence::ExhaustedWithKeys,
            _ => WatchTargetEvidence::Closed,
        }
    }
}

// Rule — Once the clock reaches the inclusive horizon, an exhausted sibling may coexist with a revoked target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revoked_watch_time_rule(created, expires, revoked, exhausted, result)))]
pub fn revoked_watch_time(created: i64, expires: i64, revoked: i64, exhausted: bool) -> bool {
    revoked >= created && (!exhausted || revoked >= expires)
}

// Rule — A retirement reference on the same resource cannot come from a later operation or a different operation at the same fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_reference_retirement_rule(prior, retire, exact, result)))]
pub fn debt_reference_retirement(prior: u64, retire: u64, exact: bool) -> bool {
    prior < retire || (prior == retire && exact)
}

// Rule — Retry during settlement preserves a due time at or above the supplied floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_retry_floor_rule(due, floor, result)))]
pub fn debt_retry_floor(due: i64, floor: i64) -> i64 {
    due.max(floor)
}

// Rule — A dispatched Home debt must identify its original Sandbox, owner and deterministic retirement debt key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_debt_origin_rule(origin, debt, result)))]
pub fn home_debt_origin(origin: (&str, &str, &str), debt: (&str, &str, &str)) -> bool {
    origin.0 == debt.0 && origin.1 == debt.1 && origin.2 == debt.2
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeDispatchRoute {
    FailedCreate,
    Retirement,
    Invalid,
}

// Rule — Equal fences select the original failed Create; an older dispatch can be removed only in a grouped retirement debt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_dispatch_route_rule(dispatch, origin, grouped, result)))]
pub fn home_dispatch_route(dispatch: u64, origin: u64, grouped: bool) -> HomeDispatchRoute {
    if dispatch == origin {
        HomeDispatchRoute::FailedCreate
    } else if dispatch < origin && grouped {
        HomeDispatchRoute::Retirement
    } else {
        HomeDispatchRoute::Invalid
    }
}

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only the lease recorded for the exact update ID can take precedence over the current lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_lease_record_rule(request, saved, result)))]
pub fn saved_lease<T>(request: &str, saved: Option<(&str, T)>) -> Option<T> {
    match saved {
        Some((update, lease)) if update == request => Some(lease),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Lease {
    Retained(bool),
    LegacyBlank,
    LegacySettled(Option<u64>),
    Invalid,
}

// Rule — The exact saved lease takes precedence. Historical rows use the original durable operation fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_lease_rule(evidence, fence, active, result)))]
pub fn lease_matches(evidence: Lease, fence: u64, active: bool) -> bool {
    match evidence {
        Lease::Retained(same) => same,
        Lease::LegacyBlank => fence == 0 && !active,
        Lease::LegacySettled(saved) => fence > 0 && saved == Some(fence),
        Lease::Invalid => false,
    }
}

// Rule — Anchored replay requires a retained cursor at or beyond the requested anchor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_anchor_rule(required, saved, requested, result)))]
pub fn anchor_allows(required: bool, saved: Option<u64>, requested: u64) -> bool {
    !required || matches!(saved, Some(anchor) if anchor >= requested)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Replay<T> {
    Missing,
    Conflict,
    Exact(T),
}

// Rule — The same update can replay only the original content and outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_replay_rule(recorded, result)))]
pub fn replay<T>(recorded: Option<(bool, bool, T)>) -> Replay<T> {
    match recorded {
        Some((true, true, value)) => Replay::Exact(value),
        Some((true, false, _)) => Replay::Conflict,
        _ => Replay::Missing,
    }
}

// Rule — Only capacity settlement can replay a failed Agent. All other replays require a live Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_status_rule(live, capacity, failed, result)))]
pub fn status_allows(live: bool, capacity: bool, failed: bool) -> bool {
    live || (capacity && failed)
}

// Rule — An open Turn cannot replay through its timeout. A closed Turn must match the exact retained head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_turn_rule(closed, timeout, after, current, result)))]
pub fn turn_allows(closed: bool, timeout: bool, after: u64, current: u64) -> bool {
    if closed {
        after == current
    } else {
        !timeout
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Identity<'a> {
    pub agent: &'a str,
    pub created_at: &'a str,
    pub creation_identity: &'a str,
    pub creation_fingerprint: &'a str,
    pub next_fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedIdentity<'a>(pub Identity<'a>);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredIdentity<'a>(pub Identity<'a>);

// Rule — Checkpoint replay belongs to the same creation of the Agent and its same next work fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_identity_rule(expected, stored, result)))]
pub fn identity_matches(expected: ExpectedIdentity<'_>, stored: StoredIdentity<'_>) -> bool {
    expected.0.agent == stored.0.agent
        && expected.0.created_at == stored.0.created_at
        && expected.0.creation_identity == stored.0.creation_identity
        && expected.0.creation_fingerprint == stored.0.creation_fingerprint
        && expected.0.next_fence == stored.0.next_fence
}

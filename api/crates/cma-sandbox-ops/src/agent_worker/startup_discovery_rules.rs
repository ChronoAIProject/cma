//! Cold-start discovery admission and cursor progression.

use crate::provenance_backfill_rules::{provenance_cursor_advances, provenance_cursor_prefix};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_discovery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentDiscoveryLane {
    Control,
    Startup,
    Skill,
}

// Rule — Visit the control, startup and skill lanes cyclically. Continue within an original sweep only through its final absolute lane index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_lane_rule(index, result)))]
pub fn startup_discovery_lane(index: usize) -> (AgentDiscoveryLane, usize, bool) {
    let (lane, next) = match index % 3 {
        0 => (AgentDiscoveryLane::Control, 1),
        1 => (AgentDiscoveryLane::Startup, 2),
        _ => (AgentDiscoveryLane::Skill, 0),
    };
    (lane, next, index < 2)
}

// Rule — Keep the current lane and cursor only for the same member, protocol and placement revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_scope_rule(stored, current, result)))]
pub fn startup_discovery_scope(
    stored: Option<(&str, u32, u64)>,
    current: (&str, u32, u64),
) -> bool {
    let Some((member, protocol, revision)) = stored else {
        return false;
    };
    member == current.0 && protocol == current.1 && revision == current.2
}

// Rule — Every discovered row must belong to the current placement and the whole page must fit its limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_page_rule(placed, limit, result)))]
pub fn startup_discovery_page(placed: &[bool], limit: u16) -> bool {
    if placed.len() > limit as usize {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= placed.len(),
        placed.len() <= limit,
        forall|i: int| 0 <= i < index ==> placed@[i],
        decreases placed.len() - index,
    ))]
    while index < placed.len() {
        if !placed[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Every directed probe row must belong to its original requested Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_probe_rule(parents, expected, result)))]
pub fn startup_discovery_probe(parents: &[&str], expected: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= parents.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] parents@[i])@ == expected@,
        decreases parents.len() - index,
    ))]
    while index < parents.len() {
        if parents[index] != expected {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The next cursor must use the current placement and strictly advance the timestamp and Agent ID key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_cursor_rule(revision, prior, following, result)))]
pub fn startup_discovery_cursor(
    revision: u64,
    prior: Option<(&[u8], &[u8])>,
    following: Option<(u64, &[u8], &[u8])>,
) -> bool {
    let Some((observed, time, id)) = following else {
        return true;
    };
    if observed != revision {
        return false;
    }
    let Some((previous_time, previous_id)) = prior else {
        return true;
    };
    let prefix = provenance_cursor_prefix(previous_time, time);
    if prefix == previous_time.len() && prefix == time.len() {
        provenance_cursor_advances(previous_id, id)
    } else {
        provenance_cursor_advances(previous_time, time)
    }
}

// Rule — Deduct only probe rows from the original count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_remaining_rule(limit, probes, result)))]
pub fn startup_discovery_remaining(limit: u16, probes: usize) -> u16 {
    if probes >= limit as usize {
        0
    } else {
        limit - probes as u16
    }
}

// Rule — Refuse a page limit outside the existing positive Store range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_limit_rule(limit, maximum, result)))]
pub fn startup_discovery_limit(limit: u16, maximum: u16) -> bool {
    limit > 0 && limit <= maximum
}

// Rule — Record a newly sampled placement only for a nonempty bucket set.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_scope_present_rule(buckets, result)))]
pub fn startup_discovery_scope_present(buckets: &[u16]) -> bool {
    !buckets.is_empty()
}

// Rule — A directed probe never advances the ordinary discovery cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_ordinary_cursor_rule(directed, result)))]
pub fn startup_discovery_ordinary_cursor(directed: bool) -> bool {
    !directed
}

// Rule — A scoped startup page is admitted only when every row fits the placement, its count is within the limit, and its cursor advances.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_discovery_page_cursor_rule(placed, limit, revision, prior, following, result)))]
pub fn startup_discovery_page_and_cursor(
    placed: &[bool],
    limit: u16,
    revision: u64,
    prior: Option<(&[u8], &[u8])>,
    following: Option<(u64, &[u8], &[u8])>,
) -> bool {
    startup_discovery_page(placed, limit) && startup_discovery_cursor(revision, prior, following)
}

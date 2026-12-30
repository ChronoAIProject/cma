#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A legacy allocation record must name the same allocation as the outer row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures legacy_history_allocation_rule(outer, inner, valid)))]
pub fn legacy_history_allocation(outer: &str, inner: Option<&str>) -> bool {
    match inner {
        Some(inner) => inner == outer,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyHistoryCount {
    Missing,
    Signed(i64),
    Invalid,
}

// Rule — Only a legacy row without policy can omit the signed count.
#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures legacy_history_count_rule(raw, policy_present, count)))]
pub fn legacy_history_count(raw: LegacyHistoryCount, policy_present: bool) -> Option<i64> {
    match raw {
        LegacyHistoryCount::Signed(value) if value >= 0 => Some(value),
        LegacyHistoryCount::Missing if !policy_present => Some(0),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacyReference<'a> {
    pub schema: u16,
    pub allocation: &'a str,
    pub kind: &'a str,
    pub target: &'a str,
    pub digest: &'a str,
}

// Rule — A stored reference replays only the same typed reference and outer allocation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(replayed => ensures legacy_history_replay_rule(expected, stored, outer, replayed)))]
pub fn legacy_history_replay(
    expected: LegacyReference<'_>,
    stored: LegacyReference<'_>,
    outer: Option<&str>,
) -> bool {
    if !legacy_history_allocation(expected.allocation, outer) {
        return false;
    }
    expected.schema == stored.schema
        && expected.allocation == stored.allocation
        && expected.kind == stored.kind
        && expected.target == stored.target
        && expected.digest == stored.digest
}

// Rule — An absent reference requires the immediate representable successor of the retained count.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures legacy_history_increment_rule(count, next)))]
pub fn legacy_history_increment(count: i64) -> Option<i64> {
    count.checked_add(1)
}

// Rule — Only a one-row match on the retained counter permits reference insertion.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures legacy_history_match_rule(matched, applied)))]
pub fn legacy_history_match(matched: u64) -> bool {
    matched == 1
}

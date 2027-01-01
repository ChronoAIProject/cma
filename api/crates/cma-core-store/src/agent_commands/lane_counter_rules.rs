//! Decode the retained command-lane counters and qualify its lease.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("lane_counter_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredLaneFence {
    Missing,
    Signed(i64),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures lane_scope_rule(expected, stored, matches)
))]
pub fn lane_scope_matches(expected: &str, stored: Option<&str>) -> bool {
    matches!(stored, Some(id) if id == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(invalid =>
    ensures invalid_lane_counters_rule(order, fence, invalid)
))]
pub fn invalid_lane_counters(order: Option<i64>, fence: Option<i64>) -> bool {
    matches!(order, Some(order) if order < 1) || matches!(fence, Some(fence) if fence < 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_counters_rule(order, fence, result)
))]
pub fn lane_counters(order: i64, fence: StoredLaneFence) -> Option<(u64, u64)> {
    let next_fence = match fence {
        StoredLaneFence::Missing => 1,
        StoredLaneFence::Signed(fence) => fence,
        StoredLaneFence::Invalid => return None,
    };
    if order < 1 || next_fence < 1 {
        return None;
    }
    Some((order as u64, next_fence as u64))
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires lease_identity_matches(expected_agent, stored_agent, fence, next_fence)
        ==> expiry_is_parseable.requires(()),
    ensures lane_lease_custody_rule(
        expected_agent, stored_agent, fence, next_fence, expiry_is_parseable, accepted
    )
))]
pub fn lane_lease_has_custody(
    expected_agent: &str,
    stored_agent: &str,
    fence: u64,
    next_fence: u64,
    expiry_is_parseable: impl FnOnce() -> bool,
) -> bool {
    stored_agent == expected_agent && fence != 0 && fence < next_fence && expiry_is_parseable()
}

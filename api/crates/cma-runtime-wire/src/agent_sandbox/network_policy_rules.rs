//! Exact native Template policy value bounds.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("network_policy_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_byte_count_rule(bytes, result)))]
pub fn network_policy_byte_count(bytes: usize) -> bool {
    bytes <= 65_536
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_list_counts_rule(first, second, result)))]
pub fn network_policy_list_counts(first: usize, second: usize) -> bool {
    first <= 64 && second <= 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_port_range_rule(begin, end, result)))]
pub fn network_policy_port_range(begin: Option<i32>, end: Option<i32>) -> bool {
    match (begin, end) {
        (None, None) => true,
        (None, Some(_)) => false,
        (Some(begin), None) => 1 <= begin && begin <= 65_535,
        (Some(begin), Some(end)) => 1 <= begin && begin <= end && end <= 65_535,
    }
}

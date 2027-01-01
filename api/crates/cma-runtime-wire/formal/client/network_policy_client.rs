use cma_runtime_wire::agent_sandbox::network_policy_rules::*;
use vstd::prelude::*;

verus! {

pub fn network_policy_bytes(bytes: usize) {
    let result = network_policy_byte_count(bytes);
    let limit = network_policy_byte_count(65_536);
    let excess = network_policy_byte_count(65_537);
    assert(result == (bytes <= 65_536) && limit && !excess); // checks network_policy_byte_count_rule with network_policy_client::network_policy_bytes in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_counts(first: usize, second: usize) {
    let result = network_policy_list_counts(first, second);
    let exact = network_policy_list_counts(64, 64);
    let left = network_policy_list_counts(65, 64);
    let right = network_policy_list_counts(64, 65);
    assert(result == (first <= 64 && second <= 64) && exact && !left && !right); // checks network_policy_list_counts_rule with network_policy_client::network_policy_counts in network_policy::network_value_decisions_preserve_exact_bounds
}

pub fn network_policy_range(begin: Option<i32>, end: Option<i32>) {
    let result = network_policy_port_range(begin, end);
    let exact = network_policy_port_range(Some(65_535), Some(65_535));
    let backwards = network_policy_port_range(Some(9090), Some(8080));
    let no_start = network_policy_port_range(None, Some(9090));
    let empty = network_policy_port_range(None, None);
    assert(result == (match (begin, end) { (None, None) => true, (None, Some(_)) => false, (Some(a), None) => 1 <= a <= 65_535, (Some(a), Some(b)) => 1 <= a <= b <= 65_535 }) && exact && !backwards && !no_start && empty); // checks network_policy_port_range_rule with network_policy_client::network_policy_range in network_policy::network_value_decisions_preserve_exact_bounds
}

}

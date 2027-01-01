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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_byte_step_rule(current, additional, result)))]
pub fn network_policy_byte_step(current: usize, additional: usize) -> (usize, bool) {
    let length = current.saturating_add(additional);
    (length, network_policy_byte_count(length))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_block_selectors_rule(namespace, pod, result)))]
pub fn network_policy_block_selectors(namespace: bool, pod: bool) -> bool {
    !namespace && !pod
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_cidr_canonical_rule(raw, rendered, address, truncated, result)))]
pub fn network_policy_cidr_canonical(raw: &str, rendered: &str, address: u128, truncated: u128) -> bool {
    raw == rendered && address == truncated
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_exclusion_rule(parent, child, contains, result)))]
pub fn network_policy_exclusion(parent: &str, child: &str, contains: bool) -> bool {
    contains && parent != child
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PolicyPort { Absent, Number(i32), Named }

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_policy_port_allowed_rule(protocol, port, end, result)))]
pub fn network_policy_port_allowed(protocol: Option<&str>, port: PolicyPort, end: Option<i32>) -> bool {
    if let Some(protocol) = protocol {
        if protocol != "TCP" && protocol != "UDP" && protocol != "SCTP" { return false; }
    }
    match port {
        PolicyPort::Named => false,
        PolicyPort::Absent => network_policy_port_range(None, end),
        PolicyPort::Number(number) => network_policy_port_range(Some(number), end),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires network_policy_entry_answers(rows, check),
    ensures network_policy_all_rule(rows, check, result),
))]
pub fn network_policy_all<'a, T, F: Fn(&'a T) -> bool>(rows: &'a [T], check: F) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), network_policy_entry_answers(rows, check),
            forall |i: int| 0 <= i < index ==> #[trigger] network_policy_entry_matches(&rows@[i], check),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(network_policy_entry_answer(&rows@[index as int], check)); }
        let accepted = check(&rows[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(network_policy_entry_matches(&rows@[index as int], check) == accepted); }
        if !accepted { return false; }
        index += 1;
    }
    true
}

//! Admission of the original Kubernetes Template network observations.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("template_network_admission_spec.rs");

// Rule — Raw and serialized policies have the same inclusive 64 KiB bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_bytes_rule(used, incoming, result)))]
pub fn network_bytes(used: usize, incoming: usize) -> Option<usize> {
    let total = used.checked_add(incoming)?;
    if total > 64 * 1024 {
        None
    } else {
        Some(total)
    }
}

// Rule — Advance the serialized byte count with saturation before checking the writer's limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_writer_bytes_result(used, incoming, limit, result)))]
pub fn network_writer_bytes(used: usize, incoming: usize, limit: usize) -> (usize, bool) {
    let total = used.saturating_add(incoming);
    (total, total <= limit)
}

// Rule — Each direction, peer list, port list and exclusion list has its own bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_count_rule(count, result)))]
pub fn network_count(count: usize) -> bool {
    count <= 64
}

// Rule — Preserve every original element of a present list and visit none for absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_optional_list_result(values, result)))]
pub fn network_optional_list<T>(values: Option<&[T]>) -> &[T] {
    match values {
        Some(values) => values,
        None => &[],
    }
}

// Rule — Pass the exact parsed address interval to validation only on a successful library parse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_parse_result(parsed, result)))]
pub fn network_parsed_address<T, E>(parsed: Result<T, E>) -> Option<T> {
    match parsed {
        Ok(address) => Some(address),
        Err(_) => None,
    }
}

// Rule — Visit entries in order and reject on the first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires network_entry_answers(entries, check),
    ensures network_entries_result(entries, check, result),
))]
pub fn network_entries_valid<'a, T, F: Fn(&'a T) -> bool>(entries: &'a [T], check: F) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= entries.len(),
            network_entry_answers(entries, check),
            forall |i: int| 0 <= i < index ==> #[trigger] network_entry_matches(entries, check, i),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(network_entry_has_one_answer(entries, check, index as int));
        }
        if !check(&entries[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!network_entry_matches(entries, check, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — An IP block must stand alone without either kind of selector.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_peer_selectors_result(namespace, pod, result)))]
pub fn network_peer_selectors_allowed(namespace: bool, pod: bool) -> bool {
    !namespace && !pod
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NetworkPort<'a> {
    Any,
    Number(i32),
    Named(&'a str),
}

// Rule — A range needs a numeric start and may include its first and last port.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_port_rule(protocol, port, end, result)))]
pub fn network_port(protocol: Option<&str>, port: NetworkPort<'_>, end: Option<i32>) -> bool {
    if let Some(protocol) = protocol {
        if protocol != "TCP" && protocol != "UDP" && protocol != "SCTP" {
            return false;
        }
    }
    match port {
        NetworkPort::Any => end.is_none(),
        NetworkPort::Named(_) => false,
        NetworkPort::Number(start) => {
            start >= 1
                && start <= 65535
                && match end {
                    Some(end) => start <= end && end <= 65535,
                    None => true,
                }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NetworkRange {
    pub ipv6: bool,
    pub address: u128,
    pub first: u128,
    pub last: u128,
}

// Rule — A block has its exact canonical spelling, no host bits and no peer selectors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_block_rule(raw, canonical, range, result)))]
pub fn network_block(raw: &str, canonical: &str, range: NetworkRange) -> bool {
    raw == canonical && range.address == range.first
}

// Rule — An exclusion is a proper contained network of the same address family.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_exclusion_rule(block, excluded, result)))]
pub fn network_exclusion(block: NetworkRange, excluded: NetworkRange) -> bool {
    block.ipv6 == excluded.ipv6
        && block.first <= excluded.first
        && excluded.last <= block.last
        && (block.first < excluded.first || excluded.last < block.last)
}

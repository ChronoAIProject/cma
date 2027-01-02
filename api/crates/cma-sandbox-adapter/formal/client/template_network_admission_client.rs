use cma_sandbox_adapter::template_network_admission::*;
use vstd::prelude::*;

verus! {

pub fn check_network_bytes(used: usize, incoming: usize) {
    let result = network_bytes(used, incoming);
    let ghost expected = used as int + incoming as int;
    assert((result is None <==> expected > 65536) && (result matches Some(size) ==> size as int == expected)); // checks network_bytes_rule with template_network_admission_client::check_network_bytes in boundary::template_network_admission::network_byte_and_list_limits_preserve_the_original_boundary
}

pub fn check_network_writer_bytes(used: usize, incoming: usize, limit: usize) {
    let result = network_writer_bytes(used, incoming, limit);
    let ghost fits_machine = used as int + incoming as int <= usize::MAX;
    assert((fits_machine ==> result.0 as int == used as int + incoming as int) && (!fits_machine ==> result.0 == usize::MAX) && (result.1 <==> result.0 <= limit)); // checks network_writer_bytes_result with template_network_admission_client::check_network_writer_bytes in boundary::template_network_admission::network_byte_and_list_limits_preserve_the_original_boundary
}

pub fn check_network_count(count: usize) {
    let result = network_count(count);
    assert(result == (count <= 64)); // checks network_count_rule with template_network_admission_client::check_network_count in boundary::template_network_admission::network_byte_and_list_limits_preserve_the_original_boundary
}

pub fn check_network_optional_list(values: Option<&[u64]>) {
    let result = network_optional_list(values);
    let absent = network_optional_list::<u64>(None);
    let original = &[7u64, 9u64];
    let present = network_optional_list(Some(original));
    assert((values is None ==> result@.is_empty()) && (values matches Some(list) ==> result == list) && absent@.is_empty() && present@ == seq![7u64, 9u64]); // checks network_optional_list_result with template_network_admission_client::check_network_optional_list in boundary::template_network_admission::network_entries_visit_every_original_value_in_order
}

pub fn check_network_parse(observed: Result<u64, u8>) {
    let result = network_parsed_address(observed);
    let bad = network_parsed_address::<u64, u8>(Err(1));
    assert((observed matches Ok(address) ==> result == Some(address)) && (observed is Err ==> result is None) && bad is None); // checks network_parse_result with template_network_admission_client::check_network_parse in boundary::template_network_admission::network_blocks_require_canonical_addresses_and_proper_subnets
}

pub fn check_network_entries<'a, T, F: Fn(&'a T) -> bool>(entries: &'a [T], check: F)
    requires network_entry_answers(entries, check),
{
    let result = network_entries_valid(entries, check);
    assert(result <==> !(exists |index: int| 0 <= index < entries@.len() && !#[trigger] network_entry_matches(entries, check, index))); // checks network_entries_result with template_network_admission_client::check_network_entries in boundary::template_network_admission::network_entries_visit_every_original_value_in_order
}

proof fn network_entries_valid_has_one_answer<'a, T, F: Fn(&'a T) -> bool>(
    entries: &'a [T], check: F, first: bool, second: bool,
)
    requires
        network_entry_answers(entries, check),
        network_entries_result(entries, check, first),
        network_entries_result(entries, check, second),
    ensures first == second,
{
}

pub fn check_network_port(protocol: Option<&str>, port: NetworkPort<'_>, end: Option<i32>) {
    let result = network_port(protocol, port, end);
    let ghost transport = protocol is None || (protocol matches Some(name) && set!["TCP"@, "UDP"@, "SCTP"@].contains(name@));
    let ghost any_port = port is Any && end is None;
    let ghost range = port matches NetworkPort::Number(start) && 1 <= start <= 65535
        && (end is None || (end matches Some(last) && start <= last <= 65535));
    assert(result == (transport && (any_port || range))); // checks network_port_rule with template_network_admission_client::check_network_port in boundary::template_network_admission::network_ports_do_not_admit_names_or_invalid_ranges
}

pub fn check_network_peer_selectors(namespace: bool, pod: bool) {
    let result = network_peer_selectors_allowed(namespace, pod);
    assert(result == (!namespace && !pod)); // checks network_peer_selectors_result with template_network_admission_client::check_network_peer_selectors in boundary::template_network_admission::network_blocks_require_canonical_addresses_and_proper_subnets
}

pub fn check_network_block(raw: &str, canonical: &str, range: NetworkRange) {
    let result = network_block(raw, canonical, range);
    assert(result == (raw@ == canonical@ && range.address == range.first)); // checks network_block_rule with template_network_admission_client::check_network_block in boundary::template_network_admission::network_blocks_require_canonical_addresses_and_proper_subnets
}

pub fn check_network_exclusion(block: NetworkRange, excluded: NetworkRange) {
    let result = network_exclusion(block, excluded);
    let ghost proper = (block.first < excluded.first && excluded.last <= block.last)
        || (block.first <= excluded.first && excluded.last < block.last);
    assert(result == (block.ipv6 == excluded.ipv6 && proper)); // checks network_exclusion_rule with template_network_admission_client::check_network_exclusion in boundary::template_network_admission::network_blocks_require_canonical_addresses_and_proper_subnets
}

}

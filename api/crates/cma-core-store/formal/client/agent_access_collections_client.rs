use cma_core_store::agent_access_requests::collections::*;
use vstd::prelude::*;

verus! {

pub fn prefix_membership_respects_end() {
    let history: &[&str] = &["first", "second"];
    let first = contains_text(history, 1, "first");
    let second = contains_text(history, 1, "second");
    assert(first && !second); // checks text_in_prefix with agent_access_collections_client::prefix_membership_respects_end in agent_access_worker::access_request_notification_keeps_history_and_phase
}

pub fn notification_history_keeps_distinct_ids() {
    proof { reveal_strlit("prior"); reveal_strlit("earlier"); reveal_strlit(""); }
    let previous: &[&str] = &["prior", "earlier"];
    assert(historical_command_matches(previous@, Some("new"), 0));
    assert(historical_command_matches(previous@, Some("new"), 1));
    let valid = command_history_is_valid(previous, Some("new"));
    assert(!historical_command_matches(previous@, Some("earlier"), 1));
    let active = command_history_is_valid(previous, Some("earlier"));
    let duplicate: &[&str] = &["prior", "prior"];
    assert(!historical_command_matches(duplicate@, None, 1));
    let repeated = command_history_is_valid(duplicate, None);
    let blank: &[&str] = &[""];
    assert(!historical_command_matches(blank@, None, 0));
    let empty = command_history_is_valid(blank, None);
    assert(valid && !active && !repeated && !empty); // checks command_history_matches with agent_access_collections_client::notification_history_keeps_distinct_ids in agent_access_worker::access_request_notification_keeps_history_and_phase
}

pub fn approval_keeps_the_exact_hash_width() {
    let exact = approval_key_hash_is_valid(64);
    let short = approval_key_hash_is_valid(63);
    let long = approval_key_hash_is_valid(65);
    assert(exact && !short && !long); // checks approval_key_hash_width with agent_access_collections_client::approval_keeps_the_exact_hash_width in agent_access_worker::access_request_approval_validates_exact_scope
}

pub fn strict_byte_order_respects_first_difference() {
    let left: &[u8] = &[b'a', b'z'];
    let right: &[u8] = &[b'b', b'a'];
    assert(first_divergence(left@, right@, 0));
    let smaller = bytes_precede(left, right);
    let prefix = bytes_precede(&[b'a'], left);
    let greater = bytes_precede(right, left);
    let equal = bytes_precede(left, left);
    assert(smaller && prefix && !greater && !equal); // checks byte_order_matches with agent_access_collections_client::strict_byte_order_respects_first_difference in agent_access_worker::access_request_approval_validates_exact_scope
}

pub fn approved_services_are_strictly_ordered() {
    let a: &[u8] = &[b'a'];
    let b: &[u8] = &[b'b'];
    assert(first_divergence(a@, b@, 0));
    let ordered: &[&[u8]] = &[a, b];
    let repeated: &[&[u8]] = &[a, a];
    let inverse: &[&[u8]] = &[b, a];
    assert(in_service_order(ordered@, 1));
    assert(!in_service_order(repeated@, 1));
    assert(!in_service_order(inverse@, 1));
    let sorted = approved_services_are_sorted(ordered);
    let duplicate = approved_services_are_sorted(repeated);
    let backwards = approved_services_are_sorted(inverse);
    assert(sorted && !duplicate && !backwards); // checks service_order_matches with agent_access_collections_client::approved_services_are_strictly_ordered in agent_access_worker::access_request_approval_validates_exact_scope
}

pub fn approval_covers_each_requested_service() {
    let proposed: &[&str] = &["github", "calendar"];
    let approved: &[&str] = &["calendar", "drive", "github"];
    let omitted: &[&str] = &["calendar", "drive"];
    assert(retained_service(proposed@, approved@, 0));
    assert(retained_service(proposed@, approved@, 1));
    assert(!retained_service(proposed@, omitted@, 0));
    let all = approved_services_cover(proposed, approved);
    let missing = approved_services_cover(proposed, omitted);
    assert(all && !missing); // checks approval_retains_proposed_services with agent_access_collections_client::approval_covers_each_requested_service in agent_access_worker::access_request_approval_validates_exact_scope
}

}

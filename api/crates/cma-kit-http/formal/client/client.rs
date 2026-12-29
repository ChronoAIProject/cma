use cma_kit_http::*;
use vstd::prelude::*;

verus! {
pub fn check_https_target_rule() {
    let actual = https_target(true, true, false, false, true);
    assert(!actual); // checks https_target_rule with check_https_target_rule in address_ranges_and_mapped_family
}

pub fn check_timeout_choice_rule() {
    let actual = earlier_request_timeout(Some(4), Some(5));
    assert(actual); // checks timeout_choice_rule with check_timeout_choice_rule in retry_budget_and_rounding
}

pub fn check_redirect_rule() {
    let actual = follow_redirect(1);
    assert(!actual); // checks redirect_rule with check_redirect_rule in redirect_responses_do_not_contact_the_next_handler
}

pub fn check_retry_seconds_rule() {
    let actual = retry_seconds(1, 1);
    assert(actual == 2); // checks retry_seconds_rule with check_retry_seconds_rule in retry_budget_and_rounding
}

pub fn check_declared_length_rule() {
    let actual = declared_length_fits(Some(5), 4);
    assert(!actual); // checks declared_length_rule with check_declared_length_rule in body_limits_known_and_streamed
}

pub fn check_chunk_rule() {
    let actual = chunk_fits(2, 2, 4);
    assert(actual); // checks chunk_rule with check_chunk_rule in body_limits_known_and_streamed
}

pub fn check_retry_budget_rule() {
    let actual = retry_fits(1, 2, 5, 3, 8);
    assert(!actual); // checks retry_budget_rule with check_retry_budget_rule in retry_budget_and_rounding
}

pub fn check_pending_slots_rule() {
    let actual = pending_slots(2, 1, 100);
    assert(actual == 1); // checks pending_slots_rule with check_pending_slots_rule in admission_waiters_and_stage_refusal_order
}

pub fn check_stage_rule() {
    let actual = valid_stage(0, 1, 2);
    assert(!actual); // checks stage_rule with check_stage_rule in admission_waiters_and_stage_refusal_order
}

pub fn check_registration_rule() {
    let actual = registration(true, false, false, 2, 2);
    assert(actual is Duplicate); // checks registration_rule with check_registration_rule in admission_waiters_and_stage_refusal_order
}

pub fn check_lease_batch_rule() {
    let actual = lease_batch(60, 0, 0);
    assert(actual == 2); // checks lease_batch_rule with check_lease_batch_rule in lease_batch_charges_literal_token_counts
}

pub fn check_v4_rule() {
    let actual = public_v4(172, 31, 255);
    assert(!actual); // checks v4_rule with check_v4_rule in address_ranges_and_mapped_family
}

pub fn check_native_v6_rule() {
    let actual = public_native_v6(0x3fff, 0);
    assert(!actual); // checks native_v6_rule with check_native_v6_rule in address_ranges_and_mapped_family
}

pub fn check_mapped_rule() {
    let actual = is_mapped(0xffff7f000001);
    assert(actual); // checks mapped_rule with check_mapped_rule in address_ranges_and_mapped_family
}

pub fn check_network_prefix_rule() {
    let actual = network_prefix(0x20010db8123456789abcdef000010002);
    assert((0x20010db8123456789abcdef000010002u128 >> 64) << 64 == 0x20010db8123456780000000000000000u128) by (bit_vector);
    assert(actual == 0x20010db8123456780000000000000000); // checks network_prefix_rule with check_network_prefix_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_forwarded_index_rule() {
    let actual = forwarded_index(3, 1);
    assert(actual == Some(1)); // checks forwarded_index_rule with check_forwarded_index_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_pseudo_v4_rule() {
    let actual = pseudo_v4(240);
    assert(actual); // checks pseudo_v4_rule with check_pseudo_v4_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_effective_limit_rule() {
    let actual = effective_limit(Some(0), 2);
    assert(actual == 1); // checks effective_limit_rule with check_effective_limit_rule in concurrency_limit_changes_without_revoking_a_permit
}

pub fn check_permit_count_rule() {
    let actual = permits_required(2, 1);
    assert(actual == 2); // checks permit_count_rule with check_permit_count_rule in concurrency_limit_changes_without_revoking_a_permit
}

pub fn check_jitter_rule() {
    let actual = jitter_percent(21);
    assert(actual == 10); // checks jitter_rule with check_jitter_rule in serving::tests::retirement_jitter_stays_within_ten_percent
}

}

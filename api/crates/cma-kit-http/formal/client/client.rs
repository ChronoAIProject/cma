use cma_kit_http::*;
use vstd::prelude::*;

verus! {
pub fn check_lease_entry_rule() {
    let actual = lease_entry(Some(&17u64), true);
    assert(match actual { LeaseEntry::Existing(entry) => *entry == 17, _ => false }); // checks lease_entry_rule with check_lease_entry_rule in lease::tests::full_table_uses_exact_charges_and_reclaims_only_idle_expired_entries
}

pub fn check_lease_capacity_rule() {
    let actual = lease_capacity_available(1, 1);
    assert(!actual); // checks lease_capacity_rule with check_lease_capacity_rule in lease::tests::full_table_uses_exact_charges_and_reclaims_only_idle_expired_entries
}

pub fn check_retirement_rule() {
    let mut retiring = true;
    let actual = begin_retirement(&mut retiring);
    assert(!actual && retiring); // checks retirement_rule with check_retirement_rule in serving::tests::shutdown_stops_admission_and_waits_for_responses_in_progress
}

pub fn check_accept_ordinal_rule() {
    let actual = accept_ordinal(10);
    assert(actual == (11, 0)); // checks accept_ordinal_rule with check_accept_ordinal_rule in serving::tests::retirement_jitter_stays_within_ten_percent
}

pub fn check_lease_charge_plan_rule() {
    let actual = prepare_lease_charge("caller", 600, &LeaseWindow { arrivals: 9, previous_arrivals: 6 }, 1, 17u64);
    assert(actual.key@ == "caller"@ && actual.limit == 600 && actual.tokens == 6 && actual.started == 17); // checks lease_charge_plan_rule with check_lease_charge_plan_rule in lease_batch_charges_literal_token_counts
}

pub fn check_single_lease_charge_rule() {
    let actual = single_lease_charge(LeaseCharge { key: "caller", limit: 600, tokens: 6, started: 17u64 });
    assert(actual.key@ == "caller"@ && actual.limit == 600 && actual.tokens == 1 && actual.started == 17); // checks single_lease_charge_rule with check_single_lease_charge_rule in lease_batch_charges_literal_token_counts
}

pub fn check_lease_refill_plan_rule() {
    let actual = lease_refill_plan(LeaseCharge { key: "caller", limit: 600, tokens: 6, started: 17u64 });
    assert(actual == (5, 17u64)); // checks lease_refill_plan_rule with check_lease_refill_plan_rule in lease_batch_charges_literal_token_counts
}

pub fn check_forwarded_token_rule() {
    let mut tokens = Vec::new();
    tokens.push("existing");
    proof { reveal_strlit(""); }
    let actual = append_forwarded_token(&mut tokens, "");
    assert(!actual && tokens@.len() == 1 && tokens@[0]@ == "existing"@); // checks forwarded_token_rule with check_forwarded_token_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_canonical_address_rule() {
    let actual = canonical_address(Address::V6(0xffffc0000213));
    assert(actual == Address::V4(0xc0000213)); // checks canonical_address_rule with check_canonical_address_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_normalize_address_rule() {
    let actual = normalize_address(Address::V6(0x20010db8123456789abcdef000010002));
    assert(actual == Address::V6(0x20010db8123456780000000000000000)); // checks normalize_address_rule with check_normalize_address_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_release_stage_rule() {
    let mut classes = [true, true];
    assert(classes@ =~= seq![true, true]);
    let actual = release_stage(&mut classes, StageIdentity { caller: [1; 32], target: [2; 32], class: 0 });
    assert(actual.remove_caller is None && actual.remove_target.0@[0] == 2 && actual.remove_target.1 == 0 && classes@[0] == false && classes@[1] == true); // checks release_stage_rule with check_release_stage_rule in admission_waiters_and_stage_refusal_order
}

pub fn check_stage_target_key_rule() {
    let actual = stage_target_key(StageIdentity { caller: [1; 32], target: [2; 32], class: 1 });
    assert(actual.0@[0] == 2 && actual.1 == 1); // checks stage_target_key_rule with check_stage_target_key_rule in admission_waiters_and_stage_refusal_order
}

pub fn check_measured_lease_batch_rule() {
    let actual = measured_lease_batch(600, &LeaseWindow { arrivals: 30, previous_arrivals: 6 }, 1);
    assert(actual == 6); // checks measured_lease_batch_rule with check_measured_lease_batch_rule in lease_batch_charges_literal_token_counts
}

pub fn check_lease_eviction_rule() {
    let actual = lease_evictable(2, Some(true));
    assert(!actual); // checks lease_eviction_rule with check_lease_eviction_rule in lease_batch_charges_literal_token_counts
}

pub fn check_adjacent_client_rule() {
    let actual = adjacent_client_index(2);
    assert(actual == Some(1)); // checks adjacent_client_rule with check_adjacent_client_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_client_selection_rule() {
    let actual = select_client_address(Address::V4(0xc0000201), false, Some(Address::V4(0xcb007107)));
    assert(actual == Address::V4(0xc0000201)); // checks client_selection_rule with check_client_selection_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_lease_event_rule() {
    let actual = lease_event(&Ok(false));
    assert(actual is Leased); // checks lease_event_rule with check_lease_event_rule in lease_batch_charges_literal_token_counts
}

pub fn check_mapped_address_rule() {
    let actual = mapped_address(0xffff7f000001);
    assert(actual == Some(0x7f000001)); // checks mapped_address_rule with check_mapped_address_rule in address_ranges_and_mapped_family
}

pub fn check_public_v4_address_rule() {
    let actual = public_v4_address(0xac1fffff);
    assert(!actual); // checks public_v4_address_rule with check_public_v4_address_rule in address_ranges_and_mapped_family
}

pub fn check_public_address_rule() {
    let actual = public_address(Address::V6(0xffff7f000001));
    assert(!actual); // checks public_address_rule with check_public_address_rule in address_ranges_and_mapped_family
}

pub fn check_keep_target_rule() {
    let actual = keep_target(true, Some(TargetHost::Literal(Address::V6(1))), false, false, false);
    assert(!actual); // checks keep_target_rule with check_keep_target_rule in address_ranges_and_mapped_family
}

pub fn check_charge_rule() {
    let actual = charge_outcome(Some(Some(3)));
    assert(actual == Err(LeaseRefusal::Limited(3))); // checks charge_rule with check_charge_rule in lease_batch_charges_literal_token_counts
}

pub fn check_fallback_rule() {
    let actual = retry_limited_batch(3, &Err(LeaseRefusal::Unavailable));
    assert(!actual); // checks fallback_rule with check_fallback_rule in lease_batch_charges_literal_token_counts
}

pub fn check_spend_rule() {
    let actual = spend_credit(1);
    assert(actual == Some(0)); // checks spend_rule with check_spend_rule in lease_batch_charges_literal_token_counts
}

pub fn check_refill_rule() {
    let actual = confirmed_balance(3);
    assert(actual == 2); // checks refill_rule with check_refill_rule in lease_batch_charges_literal_token_counts
}

pub fn check_discard_rule() {
    let actual = discard_plan(2);
    assert(actual == (2, 0)); // checks discard_rule with check_discard_rule in lease_batch_charges_literal_token_counts
}

pub fn check_lease_observation_rule() {
    let actual = lease_observation(90_000_000_000, Some(0), &LeaseWindow { arrivals: 4, previous_arrivals: 9 });
    assert(actual.rotate && actual.discard && actual.window.previous_arrivals == 4 && actual.window.arrivals == 1); // checks lease_observation_rule with check_lease_observation_rule in lease_batch_charges_literal_token_counts
}

pub fn check_corroboration_rule() {
    let actual = check_adjacent_visitor(true, true, false);
    assert(!actual); // checks corroboration_rule with check_corroboration_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_single_ip_header_rule() {
    let actual = single_ip_header(false, 4, 4);
    assert(!actual); // checks single_ip_header_rule with check_single_ip_header_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_proxy_selection_rule() {
    let actual = cloudflare_client(Address::V4(0xc6336401), Some(Address::V4(0xcb007102)), Some(Address::V4(0xcb007103)));
    assert(actual == Address::V4(0xc6336401)); // checks proxy_selection_rule with check_proxy_selection_rule in forwarded_peer_precedence_and_network_prefix
}

pub fn check_keep_caller_rule() {
    let actual = keep_caller(&[true, true], 0);
    assert(actual); // checks keep_caller_rule with check_keep_caller_rule in admission_waiters_and_stage_refusal_order
}

pub fn check_permit_is_current_rule() {
    let actual = permit_is_current(2, 1);
    assert(!actual); // checks permit_is_current_rule with check_permit_is_current_rule in concurrency_limit_changes_without_revoking_a_permit
}

pub fn check_retention_rule() {
    let actual = retention_mode(false, true);
    assert(actual is Stream); // checks retention_rule with check_retention_rule in serving::tests::http1_response_in_progress_finishes_before_its_aged_connection_closes
}

pub fn check_accept_retry_rule() {
    let actual = retry_accept_now(AcceptFailure::Reset);
    assert(actual); // checks accept_retry_rule with check_accept_retry_rule in serving::tests::only_transient_connection_errors_skip_backoff
}

pub fn check_body_append_rule() {
    let mut bytes = Vec::new();
    bytes.push(97u8);
    let actual = append_chunk(&mut bytes, &[98u8], 2);
    assert(actual && bytes@ == seq![97u8, 98u8]); // checks body_append_rule with check_body_append_rule in body_limits_known_and_streamed
}

pub fn check_body_start_rule() {
    let actual = body_start(Some(5), 4, true);
    assert(actual.is_none()); // checks body_start_rule with check_body_start_rule in body_limits_known_and_streamed
}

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
    let actual = registration(StageIdentity { caller: [1; 32], target: [2; 32], class: 1 }, false, false, false, 1, 2);
    assert(match actual { Registration::Accept(identity) => identity.caller@[0] == 1 && identity.target@[0] == 2 && identity.class == 1, _ => false }); // checks registration_rule with check_registration_rule in admission_waiters_and_stage_refusal_order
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

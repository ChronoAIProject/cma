use cma_kit_http::*;
use vstd::prelude::*;

verus! {
pub fn check_lease_entry_at() {
    let due = lease_entry_at::<u64>(None, Some(0));
    let later = lease_entry_at::<u64>(None, None);
    let existing = lease_entry_at(Some(&21u64), Some(0));
    assert(due is Cleanup && later is Vacant // checks lease_entry_at_rule with check_lease_entry_at in lease::full_table_respects_in_flight_expiry_and_cleanup_cadence
        && match existing { LeaseEntry::Existing(value) => *value == 21, _ => false });
}

pub fn check_lease_idle_for_lock() {
    let retained = lease_idle_for_lock(2);
    let idle = lease_idle_for_lock(1);
    let absent = lease_idle_for_lock(0);
    assert(!retained && idle && !absent); // checks lease_idle_for_lock_rule with check_lease_idle_for_lock in lease::full_table_respects_in_flight_expiry_and_cleanup_cadence
}

pub fn check_lease_evictable_at() {
    let live = lease_evictable_at(1, None);
    let exact = lease_evictable_at(1, Some(0));
    let held = lease_evictable_at(2, Some(0));
    assert(!live && exact && !held); // checks lease_evictable_at_rule with check_lease_evictable_at in lease::full_table_respects_in_flight_expiry_and_cleanup_cadence
}

pub fn check_lease_authorize_route() {
    let direct = lease_authorize_route::<u64>(None, "original-key", 617);
    let cached = lease_authorize_route(Some(21u64), "original-key", 617);
    assert(direct == LeaseAuthorize::Direct { key: "original-key", limit: 617, tokens: 1 } // checks lease_authorize_route_rule with check_lease_authorize_route in lease::full_table_respects_in_flight_expiry_and_cleanup_cadence
        && cached == LeaseAuthorize::Cached(21u64));
}

pub fn check_lease_in_flight(owners: usize) {
    let zero = lease_in_flight(0);
    let table_owner = lease_in_flight(1);
    let contenders = lease_in_flight(9);
    let count = lease_in_flight(owners);
    assert(zero == 0 && table_owner == 0 && contenders == 8 // checks lease_in_flight_rule with check_lease_in_flight in lease::waiting_owners_share_the_next_confirmed_charge
        && (owners as int > u32::MAX as int ==> count == u32::MAX));
}

pub fn check_jittered_age_parts() {
    let exact = jittered_age_parts(300, 0, 10);
    let half_even = jittered_age_parts(0, 5, 10);
    let half_odd = jittered_age_parts(0, 15, 10);
    let maximum = jittered_age_parts(u64::MAX, 999_999_999, 10);
    assert(exact == (330, 0) && half_even == (0, 5) && half_odd == (0, 17) // checks jittered_age_parts_rule with check_jittered_age_parts in retirement_jitter_stays_within_ten_percent
        && maximum == (u64::MAX, 999_999_999));
}

pub fn check_lease_entry_rule() {
    let actual = lease_entry(Some(&17u64), true);
    assert(match actual { LeaseEntry::Existing(entry) => *entry == 17, _ => false }); // checks lease_entry_rule with check_lease_entry_rule in lease::full_table_respects_in_flight_expiry_and_cleanup_cadence
}

pub fn check_lease_capacity_rule() {
    let actual = lease_capacity_available(1, 1);
    assert(!actual); // checks lease_capacity_rule with check_lease_capacity_rule in lease::full_table_respects_in_flight_expiry_and_cleanup_cadence
}

pub fn check_retirement_rule() {
    let mut retiring = true;
    let actual = begin_retirement(&mut retiring);
    assert(!actual && retiring); // checks retirement_rule with check_retirement_rule in serving::shutdown_stops_admission_and_waits_for_responses_in_progress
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
    assert(actual is Stream); // checks retention_rule with check_retention_rule in retained_body_keeps_the_permit_with_the_final_byte_owner
}

pub fn check_accept_retry_rule(error: AcceptFailure) {
    let answer = retry_accept_now(error);
    assert(answer <==> (error is Refused || error is Aborted || error is Reset));
    let refused = retry_accept_now(AcceptFailure::Refused);
    let aborted = retry_accept_now(AcceptFailure::Aborted);
    let reset = retry_accept_now(AcceptFailure::Reset);
    let other = retry_accept_now(AcceptFailure::Other);
    assert(refused && aborted && reset && !other); // checks accept_retry_rule with check_accept_retry_rule in serving::tests::only_transient_connection_errors_skip_backoff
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
    let actual = registration(StageIdentity { caller: [1; 32], target: [2; 32], class: 1 }, Some(&[true, false]), false, 1, 1);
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

pub fn held_leases_survive_eviction(owners: usize, expired: Option<bool>) {
    let evict = lease_evictable(owners, expired);
    match expired {
        Some(true) => assert(evict == (owners == 1)),
        _ => assert(!evict),
    }
    let idle = lease_evictable(1, Some(true));
    assert(idle);
}

pub fn spending_uses_exactly_one_credit(remaining: u32) {
    let result = spend_credit(remaining);
    assert((result is Some) <==> (remaining > 0));
    assert(result is Some ==> result->Some_0 as int + 1 == remaining as int);
    let empty = spend_credit(0);
    assert(empty is None);
}

pub fn lease_store_errors_preserve_their_delay(delay: u64) {
    let limited = charge_outcome(Some(Some(delay)));
    assert(limited == Err(LeaseRefusal::Limited(delay)));
    let charged = charge_outcome(Some(None));
    assert(charged is Ok);
    let unavailable = charge_outcome(None);
    assert(unavailable == Err(LeaseRefusal::Unavailable));
}

pub fn only_declined_batches_retry_a_single_charge(count: u32, delay: u64) {
    let retry = retry_limited_batch(count, &Err(LeaseRefusal::Limited(delay)));
    assert(retry <==> (count > 1));
    let batch = retry_limited_batch(3, &Err(LeaseRefusal::Limited(2)));
    assert(batch);
    let one = retry_limited_batch(1, &Err(LeaseRefusal::Limited(2)));
    assert(!one);
}

pub fn a_changed_limit_invalidates_the_acquired_permit(sampled: u32, current: u32) {
    let keep = permit_is_current(sampled, current);
    assert(keep <==> (sampled == current));
    let unchanged = permit_is_current(2, 2);
    assert(unchanged);
}

pub fn declared_length_must_fit_the_requested_limit(length: u64, limit: u64) {
    let allowed = declared_length_fits(Some(length), limit);
    assert(allowed <==> (length <= limit));
    let fits = declared_length_fits(Some(4), 4);
    assert(fits);
}

pub fn streamed_prefix_must_fit_the_requested_limit(used: usize, chunk: usize, limit: usize) {
    let allowed = chunk_fits(used, chunk, limit);
    assert(allowed <==> (used as int + chunk as int <= limit as int));
    let oversized = chunk_fits(2, 3, 4);
    assert(!oversized);
}

pub fn reserved_body_capacity_preserves_the_accepted_length(length: usize, limit: usize) {
    let initial = body_start(Some(length as u64), limit, true);
    assert((initial is Some) <==> (length <= limit));
    assert(initial is Some ==> initial->Some_0 == length);
    let fits = body_start(Some(4), 4, true);
    assert(fits == Some(4));
}

pub fn https_syntax_requires_a_plain_host(
    https: bool, host: bool, user: bool, password: bool, fragment: bool,
) {
    let allowed = https_target(https, host, user, password, fragment);
    assert(allowed ==> (https && host));
    assert((user || password || fragment) ==> !allowed);
    let plain = https_target(true, true, false, false, false);
    assert(plain);
}

pub fn public_targets_require_https_even_for_named_hosts(https: bool) {
    let allowed = keep_target(https, Some(TargetHost::Domain), false, false, false);
    assert(allowed <==> https);
    let named = keep_target(true, Some(TargetHost::Domain), false, false, false);
    assert(named);
}

pub fn accept_retries_are_limited_to_connection_errors(error: AcceptFailure) {
    let retry = retry_accept_now(error);
    assert(retry <==> !(error is Other));
    let other = retry_accept_now(AcceptFailure::Other);
    assert(!other);
}

pub fn redirects_are_refused_at_every_hop(hop: usize) {
    let follow = follow_redirect(hop);
    assert(!follow);
    let first = follow_redirect(0);
    assert(!first);
}

pub fn cached_leases_outrank_cleanup(entry: &u64, due: bool) {
    let existing = lease_entry(Some(entry), due);
    assert(match existing { LeaseEntry::Existing(found) => *found == *entry, _ => false });
    let sweep = lease_entry::<u64>(None, true);
    assert(sweep is Cleanup);
    let vacant = lease_entry::<u64>(None, false);
    assert(vacant is Vacant);
}

pub fn only_under_capacity_tables_admit_new_entries(count: usize, capacity: usize) {
    let admitted = lease_capacity_available(count, capacity);
    assert(admitted <==> (count < capacity));
    let room = lease_capacity_available(1, 2);
    assert(room);
}

pub fn retirement_starts_once(previous: bool) {
    let mut retiring = previous;
    let first = begin_retirement(&mut retiring);
    assert(retiring && first == !previous);
    let mut idle = false;
    let started = begin_retirement(&mut idle);
    assert(started && idle);
}

pub fn accept_ordinal_wraps_and_drives_the_jitter(previous: u64) {
    let (ordinal, jitter) = accept_ordinal(previous);
    assert(previous < u64::MAX ==> ordinal as int == previous as int + 1);
    assert(ordinal as int % 11 == jitter as int);
    let rollover = accept_ordinal(u64::MAX);
    assert(rollover == (0u64, 0u64));
}

pub fn batch_charge_carries_the_original_key_and_clock(key: &str, limit: u32, started: u64, prior: u32) {
    let window = LeaseWindow { arrivals: 50, previous_arrivals: prior };
    let planned = prepare_lease_charge(key, limit, &window, 1, started);
    assert(planned.key@ == key@ && planned.limit == limit && planned.started == started);
    let cold = prepare_lease_charge("first", 30, &LeaseWindow { arrivals: 2, previous_arrivals: 0 }, 1, 3u64);
    assert(cold.tokens == 1 && cold.started == 3);
}

pub fn single_charge_keeps_the_original_limit_and_clock(key: &str, limit: u32, tokens: u32, started: u64) {
    let single = single_lease_charge(LeaseCharge { key, limit, tokens, started });
    assert(single.tokens == 1 && single.key@ == key@ && single.limit == limit && single.started == started);
    let already_single = single_lease_charge(LeaseCharge { key: "same", limit: 2, tokens: 1, started: 13u64 });
    assert(already_single.tokens == 1 && already_single.started == 13);
}

pub fn confirmed_refills_keep_the_precharge_clock(tokens: u32, started: u64)
    requires tokens > 0,
{
    let (remaining, sampled) = lease_refill_plan(LeaseCharge { key: "caller", limit: 600, tokens, started });
    assert(remaining as int + 1 == tokens as int && sampled == started);
    let exhausted = lease_refill_plan(LeaseCharge { key: "caller", limit: 600, tokens: 1, started: 2u64 });
    assert(exhausted == (0u32, 2u64));
}

pub fn forwarding_appends_only_nonempty_tokens(token: &str) {
    let mut addresses: Vec<&str> = Vec::new();
    let accepted = append_forwarded_token(&mut addresses, token);
    assert(accepted <==> (token@.len() > 0));
    assert(accepted ==> addresses@ == seq![token]);
    let mut chain: Vec<&str> = Vec::new();
    proof { reveal_strlit("8.8.8.8"); }
    let accepted = append_forwarded_token(&mut chain, "8.8.8.8");
    assert(accepted && chain@.len() == 1 && chain@[0]@ == "8.8.8.8"@);
}

pub fn native_ipv4_addresses_keep_their_identity(address: u32) {
    let canonical = canonical_address(Address::V4(address));
    assert(canonical == Address::V4(address));
    let loopback = canonical_address(Address::V6(1));
    assert(loopback == Address::V6(1));
}

pub fn normalized_ipv4_addresses_keep_their_identity(address: u32) {
    let normalized = normalize_address(Address::V4(address));
    assert(normalized == Address::V4(address));
    let mapped = normalize_address(Address::V6(0xffff7f000001));
    assert(mapped == Address::V4(0x7f000001));
}

pub fn a_release_preserves_the_other_stage_class(held: bool) {
    let mut classes = [true, held];
    let released = release_stage(&mut classes, StageIdentity { caller: [1; 32], target: [2; 32], class: 0 });
    assert(!classes@[0] && classes@[1] == held);
    assert((released.remove_caller is None) <==> held);
    let mut one = [true, false];
    let caller = [1u8; 32];
    let released = release_stage(&mut one, StageIdentity { caller, target: [2; 32], class: 0 });
    assert(released.remove_caller == Some(caller));
}

pub fn stage_keys_use_the_target_and_class(identity: StageIdentity) {
    let target = identity.target;
    let class = identity.class;
    let key = stage_target_key(identity);
    assert(key.0 == target && key.1 == class);
    let same_target_other_class = stage_target_key(StageIdentity { caller: [1; 32], target: [2; 32], class: 0 });
    assert(same_target_other_class.0@[0] == 2 && same_target_other_class.1 == 0);
}

pub fn measured_lease_demand_ignores_unfinished_windows(current: u32, prior: u32, limit: u32, in_flight: u32) {
    let sample = measured_lease_batch(limit, &LeaseWindow { arrivals: current, previous_arrivals: prior }, in_flight);
    let other = measured_lease_batch(limit, &LeaseWindow { arrivals: 0, previous_arrivals: prior }, in_flight);
    assert(sample == other);
    let first_window = measured_lease_batch(60, &LeaseWindow { arrivals: 30, previous_arrivals: 0 }, 0);
    assert(first_window == 2);
}

pub fn adjacent_client_requires_an_upstream_slot(upstream: usize) {
    let adjacent = adjacent_client_index(upstream);
    assert((adjacent is Some) <==> (upstream > 0));
    assert(adjacent is Some ==> adjacent->Some_0 as int + 1 == upstream as int);
    let missing = adjacent_client_index(0);
    assert(missing is None);
}

pub fn only_trusted_peers_can_supply_an_address(peer: Address, forwarded: Address, peer_allowed: bool) {
    let selected = select_client_address(peer, peer_allowed, Some(forwarded));
    assert(peer_allowed ==> selected == forwarded);
    assert(!peer_allowed ==> selected == peer);
    let forwarded_selected = select_client_address(Address::V4(1), true, Some(Address::V4(2)));
    assert(forwarded_selected == Address::V4(2));
}

pub fn a_confirmed_lease_and_store_charge_emit_distinct_events(charged: bool) {
    let event = lease_event(&Ok(charged));
    assert((event is Charged) <==> charged);
    assert((event is Leased) <==> !charged);
    let unavailable = lease_event(&Err(LeaseRefusal::Unavailable));
    assert(unavailable is Unavailable);
}

pub fn mapped_addresses_keep_the_low_ipv4_word(address: u128) {
    let mapped = mapped_address(address);
    assert(mapped is Some ==> mapped->Some_0 as int == address as int % 4_294_967_296);
    let native = mapped_address(1);
    assert(native is None);
}

pub fn mapped_loopback_cannot_be_a_public_address(mapped: u128)
    requires 0xffff00000000u128 <= mapped <= 0xffffffffffffu128,
{
    let word = mapped_address(mapped);
    assert(word is Some);
    let original = public_address(Address::V6(mapped));
    let unpacked = public_address(Address::V4(word.unwrap_or(0)));
    assert(original == unpacked);
    let loopback = public_address(Address::V6(0xffff7f000001));
    assert(!loopback);
    let public = public_address(Address::V4(0x08080808));
    assert(public);
}

pub fn loopback_ipv4_words_are_private(address: u32)
    requires 0x7f000000u32 <= address <= 0x7fffffffu32,
{
    let public = public_v4_address(address);
    assert(!public);
    let public_address = public_v4_address(0x08080808);
    assert(public_address);
}

pub fn a_confirmed_charge_spends_one_token(tokens: u32)
    requires tokens > 0,
{
    let remaining = confirmed_balance(tokens);
    assert(remaining as int + 1 == tokens as int);
    let no_credit_left = confirmed_balance(1);
    assert(no_credit_left == 0);
}

pub fn only_plain_edge_requests_can_corroborate_an_visitor(edge: bool, worker: bool, override_v6: bool) {
    let corroborate = check_adjacent_visitor(edge, worker, override_v6);
    assert(corroborate <==> (edge && !worker && !override_v6));
    let direct = check_adjacent_visitor(true, false, false);
    assert(direct);
}

pub fn header_text_has_one_nonempty_unpadded_address(single: bool, length: usize, trimmed: usize) {
    let accepted = single_ip_header(single, length, trimmed);
    assert(accepted <==> (single && length > 0 && length == trimmed));
    let direct = single_ip_header(true, 7, 7);
    assert(direct);
}

pub fn a_missing_adjacent_hop_keeps_the_upstream_address(upstream: Address, reported: Option<Address>) {
    let chosen = cloudflare_client(upstream, None, reported);
    assert(chosen == upstream);
    let visitor = Address::V4(0x08080808);
    let confirmed = cloudflare_client(Address::V4(0x01010101), Some(visitor), Some(visitor));
    assert(confirmed == visitor);
}

pub fn a_caller_is_kept_if_another_class_remains(other: bool) {
    let retained = keep_caller(&[true, other], 0);
    assert(retained == other);
    let final_class = keep_caller(&[true], 0);
    assert(!final_class);
}

pub fn disabled_retention_does_not_retain_an_empty_body(enabled: bool, empty: bool) {
    let mode = retention_mode(enabled, empty);
    assert((mode is Stream) <==> !enabled);
    assert((mode is Release) <==> (enabled && empty));
    let stream = retention_mode(true, false);
    assert(stream is LastByteOwner);
}

pub fn an_oversized_chunk_leaves_the_accepted_prefix_unchanged(chunk: &[u8], maximum: usize) {
    let mut body = Vec::new();
    body.push(97u8);
    let appended = append_chunk(&mut body, chunk, maximum);
    assert((!appended) ==> body@ == seq![97u8]);
    let mut body = Vec::new();
    body.push(97u8);
    let oversized = append_chunk(&mut body, &[98u8, 99u8], 2);
    assert(!oversized && body@ == seq![97u8]);
}

pub fn request_timeout_never_displaces_an_equal_or_earlier_caller_deadline(request: u128, caller: u128) {
    let use_request = earlier_request_timeout(Some(request), Some(caller));
    assert(use_request <==> (request < caller));
    let equal = earlier_request_timeout(Some(4), Some(4));
    assert(!equal);
}

pub fn retry_seconds_are_positive_and_do_not_round_down(seconds: u64, nanos: u32) {
    let rounded = retry_seconds(seconds, nanos);
    assert(rounded >= 1 && rounded >= seconds);
    let saturated = retry_seconds(u64::MAX, 1);
    assert(saturated == u64::MAX);
}

pub fn retry_requires_time_left_after_delay_and_floor(
    attempt: u8, attempts: u8, delay: u128, floor: u128, remaining: u128,
) {
    let allowed = retry_fits(attempt, attempts, delay, floor, remaining);
    assert(allowed <==> (attempt < attempts && remaining as int > delay as int + floor as int));
    let fits = retry_fits(1, 2, 5, 3, 9);
    assert(fits);
}

pub fn queue_slots_never_exceed_rate_or_limit(rate: u32, concurrency: u32, limit: u32) {
    let slots = pending_slots(rate, concurrency, limit);
    assert(slots <= rate && slots <= limit);
    let full = pending_slots(2, 2, 100);
    assert(full == 0);
}

pub fn a_stage_demands_one_slot_from_an_existing_class(class: usize, classes: usize, demand: u32) {
    let allowed = valid_stage(class, classes, demand);
    assert(allowed <==> (demand == 1 && class < classes));
    let valid = valid_stage(0, 1, 1);
    assert(valid);
}

pub fn stage_duplicates_win_over_capacity<const N: usize>(
    identity: StageIdentity,
    classes: &[bool; N],
    callers: usize,
    capacity: usize,
)
    requires identity.class < N,
{
    let prior_caller = registration(identity, Some(classes), false, callers, capacity);
    assert((prior_caller is Duplicate) <==> classes@[identity.class as int]);
    let occupied_target = registration::<N>(identity, None, true, callers, capacity);
    assert(occupied_target is Duplicate);
    let new_caller = registration::<N>(identity, None, false, callers, capacity);
    assert((new_caller is Capacity) <==> callers >= capacity);
}

pub fn lease_batches_never_request_zero_tokens(limit: u32, history: u32, in_flight: u32) {
    let tokens = lease_batch(limit, history, in_flight);
    assert(tokens >= 1);
    let low_rate = lease_batch(59, 0, 0);
    assert(low_rate == 1);
}

pub fn private_ipv4_prefixes_are_refused(second: u8, third: u8) {
    let private = public_v4(10, second, third);
    assert(!private);
    let public = public_v4(8, 8, 8);
    assert(public);
}

pub fn only_global_unicast_ipv6_prefixes_can_be_public(first: u16, second: u16) {
    let public = public_native_v6(first, second);
    assert(public ==> (0x2000 <= first < 0x4000));
    let public_address = public_native_v6(0x2001, 0x4860);
    assert(public_address);
}

pub fn ipv4_mapping_requires_the_complete_prefix(address: u128) {
    let mapped = is_mapped(address);
    assert(mapped <==> (0xffff00000000u128 <= address <= 0xffffffffffffu128));
    let native = is_mapped(0xfffe7f000001);
    assert(!native);
}

pub fn ipv6_network_prefix_contains_the_address(address: u128) {
    let prefix = network_prefix(address);
    assert(prefix <= address);
    assert((address as int - prefix as int) < 18_446_744_073_709_551_616int);
    let boundary = network_prefix(0x20010db8123456780000000000000000u128);
    assert(boundary == 0x20010db8123456780000000000000000u128);
}

pub fn a_forwarded_index_requires_an_unskipped_address(length: usize, skipped: usize) {
    let index = forwarded_index(length, skipped);
    assert((index is None) <==> (length <= skipped));
    assert(index is Some ==> index->Some_0 as int + skipped as int + 1 == length as int);
    let no_hops_left = forwarded_index(3, 3);
    assert(no_hops_left is None);
}

pub fn pseudo_ipv4_is_confined_to_the_reserved_range(first: u8) {
    let pseudo = pseudo_v4(first);
    assert(pseudo <==> (first >= 240));
    let ordinary = pseudo_v4(239);
    assert(!ordinary);
}

pub fn caller_limits_are_clamped_to_available_permits(value: u16, maximum: u32)
    requires maximum > 0,
{
    let effective = effective_limit(Some(value), maximum);
    assert(1 <= effective <= maximum);
    let capped = effective_limit(Some(10), 3);
    assert(capped == 3);
}

pub fn admission_retains_one_permit_after_accounting_for_headroom(maximum: u32, limit: u32)
    requires 1 <= limit <= maximum,
{
    let acquired = permits_required(maximum, limit);
    assert(acquired as int + limit as int == maximum as int + 1);
    let no_headroom = permits_required(4, 4);
    assert(no_headroom == 1);
}

pub fn connection_jitter_is_bounded(sequence: u64) {
    let jitter = jitter_percent(sequence);
    assert(jitter <= 10);
    let resets = jitter_percent(22);
    assert(resets == 0);
}

pub fn discarding_credit_leaves_no_spendable_balance(balance: u32) {
    let discarded = discard_plan(balance);
    assert(discarded.0 as int == balance as int && discarded.1 == 0);
    let empty = discard_plan(0);
    assert(empty == (0u64, 0u32));
}

pub fn a_lease_observes_expiry_and_the_first_window_boundary(age: u128, elapsed: Option<u128>) {
    let observation = lease_observation(age, elapsed, &LeaseWindow { arrivals: 4, previous_arrivals: 9 });
    assert(observation.rotate <==> (age >= 90_000_000_000u128));
    assert(observation.discard <==> (elapsed is Some));
    let still_live = lease_observation(89_999_999_999, None, &LeaseWindow { arrivals: 4, previous_arrivals: 9 });
    assert(!still_live.discard && !still_live.rotate && still_live.window.previous_arrivals == 9);
}

pub fn check_queue_poll_order_rule() {
    let stages = queue_poll_order();
    assert(stages@[0] is Withdrawal && stages@[1] is Deadline && stages@[2] is Permit); // checks queue_poll_order_rule with check_queue_poll_order_rule in caller_sets_queue_capacity_and_wait
}

pub fn check_queue_result_rule(permit: u64) {
    let acquired = queue_result(Ok(permit));
    assert(acquired == Ok(permit));
    let withdrawn = queue_result::<u64>(Err(QueueRefusal::Withdrawn));
    let timed_out = queue_result::<u64>(Err(QueueRefusal::TimedOut));
    let full = queue_result::<u64>(Err(QueueRefusal::Capacity));
    assert(withdrawn == Err(Refusal::Draining) && timed_out == Err(Refusal::Limited(1)) && full == Err(Refusal::Limited(1))); // checks queue_result_rule with check_queue_result_rule in caller_sets_queue_capacity_and_wait
}

pub fn check_anonymous_charge_rule(permit: u64, wait: u64) {
    let acquired = anonymous_charge(permit, None);
    assert(acquired == Ok(permit));
    let refused = anonymous_charge(permit, Some(wait));
    assert(refused == Err(Refusal::Limited(wait)));
    let literal = anonymous_charge(7u64, Some(3));
    assert(literal == Err(Refusal::Limited(3))); // checks anonymous_charge_rule with check_anonymous_charge_rule in an_acquired_slot_still_requires_a_rate_charge
}

pub fn check_semaphore_capacity_rule() {
    let last = semaphore_capacity(u32::MAX as usize);
    let normal = semaphore_capacity(2);
    let over_width = (u32::MAX as usize).checked_add(1);
    let refuses_over_width = match over_width {
        Some(value) => semaphore_capacity(value).is_none(),
        None => true,
    };
    assert(last == Some(u32::MAX) && normal == Some(2) && refuses_over_width); // checks semaphore_capacity_rule with check_semaphore_capacity_rule in semaphore_capacity_adapter_keeps_the_rust_conversion_boundary
}

pub fn semaphore_capacity_preserves_supported_values(capacity: usize) {
    let selected = semaphore_capacity(capacity);
    assert((selected is None) <==> (capacity as int > u32::MAX as int));
    assert(selected is Some ==> selected->Some_0 as int == capacity as int);
}
pub fn check_header_rewrite_rule(value: u64) {
    let removed = header_rewrite::<u64>(None);
    let replaced = header_rewrite(Some(value));
    let literal = header_rewrite(Some(17u64));
    assert(removed is Remove && replaced == HeaderRewrite::Replace(value) && literal == HeaderRewrite::Replace(17)); // checks header_rewrite_rule with check_header_rewrite_rule in header_rewrite_clears_duplicates_before_inserting_the_replacement
}

pub fn check_response_limit_rule(hint: u64) {
    let declared = response_limit(Some(64), Some(hint), 64);
    let too_large = response_limit(Some(65), Some(1), 64);
    let advisory = response_limit(None, Some(hint), 64);
    let unknown = response_limit(None, None, 64);
    assert(declared == Some(64) && too_large is None && advisory is Some && advisory->Some_0 as int <= hint as int && advisory->Some_0 <= 64 && unknown == Some(64)); // checks response_limit_rule with check_response_limit_rule in response_budget_checks_exact_lengths_and_rounds_permits_up
}

pub fn check_response_permits_rule(size: usize) {
    let byte_units = response_permits(size, 1, 0);
    let exact = response_permits(64, 64, 1);
    let rounds = response_permits(65, 64, 1);
    let invalid = response_permits(65, 0, 1);
    assert(byte_units == Some(size) && exact == Some(0) && rounds == Some(1) && invalid is None); // checks response_permits_rule with check_response_permits_rule in response_budget_checks_exact_lengths_and_rounds_permits_up
}

pub fn check_read_wait_advances_rule(previous: usize, current: usize) {
    let finished = read_wait_advances(previous, None);
    let stalled = read_wait_advances(previous, Some(previous));
    let changed = read_wait_advances(previous, Some(current));
    let wrapped = read_wait_advances(usize::MAX, Some(0));
    assert(!finished && !stalled && (changed <==> (previous < current || current < previous)) && wrapped); // checks read_wait_advances_rule with check_read_wait_advances_rule in progress_wait_keeps_position_and_refuses_a_stalled_queue
}

pub fn check_keyed_budget_slot_rule() {
    let actual = keyed_budget_at(&[4u64, 8], 1);
    let missing = keyed_budget_at(&[4u64, 8], 2);
    assert(actual == Some(&8u64) && missing.is_none()); // checks keyed_budget_slot_rule with check_keyed_budget_slot_rule in keyed_budgets_separate_keys_and_slots
}

pub fn check_keyed_cleanup_rule() {
    let actual = keyed_cleanup_plan(&[3u64, 7], 1024, 1024);
    assert(actual is Some && actual->Some_0@ == seq![3u64, 7u64]); // checks keyed_cleanup_rule with check_keyed_cleanup_rule in keyed_budgets_separate_keys_and_slots
}


pub fn keyed_budget_returns_the_requested_entry(limits: &[u64], slot: usize) {
    let selected = keyed_budget_at(limits, slot);
    assert((selected is None) <==> (slot as int >= limits@.len()));
    assert(selected is Some ==> *selected->Some_0 == limits@[slot as int]);
}

pub fn keyed_cleanup_only_runs_on_a_multiple(limits: &[u64], ordinal: u64, every: u64) {
    let selected = keyed_cleanup_plan(limits, ordinal, every);
    assert((selected is Some) <==> (every > 0 && ordinal as int % every as int == 0));
    assert(selected is Some ==> selected->Some_0@ == limits@);
}
pub fn check_local_charge_rule(wait: u64) {
    let accepted = local_charge(Ok(()));
    let refused = local_charge(Err(wait));
    let literal = local_charge(Err(7));
    assert(accepted is Continue && refused == LocalCharge::Refuse(wait) && literal == LocalCharge::Refuse(7)); // checks local_charge_rule with check_local_charge_rule in local_refusal_does_not_start_the_shared_charge
}

pub fn check_window_reservation_rule(used: u32, limit: u32) {
    let same = window_reservation(86, 86, used, limit);
    let reset = window_reservation(86, 87, 32, 2);
    let full = window_reservation(86, 86, 2, 2);
    let zero = window_reservation(86, 87, 32, 0);
    let last = window_reservation(86, 86, u32::MAX - 1, u32::MAX);
    let saturated = window_reservation(86, 86, u32::MAX, u32::MAX);
    assert(same.reset is None && (same.count is None <==> used >= limit) && (same.count is Some ==> same.count->Some_0 as int == used as int + 1) && reset.reset == Some(87) && reset.count == Some(1) && full.count is None && zero.reset == Some(87) && zero.count is None && last.count == Some(u32::MAX) && saturated.count is None); // checks window_reservation_rule with check_window_reservation_rule in window_reservations_are_keyed_and_expire_together
}

pub fn check_window_release_rule(active: u64, original: u64) {
    let missing = window_release(original, active, None);
    let stale = window_release(86, 87, Some(2));
    let last = window_release(86, 86, Some(1));
    let remaining = window_release(86, 86, Some(3));
    assert(missing is Keep && stale is Keep && last is Remove && remaining == WindowRelease::Replace(2)); // checks window_release_rule with check_window_release_rule in window_reservations_are_keyed_and_expire_together
}

pub fn check_window_drop_target_rule(held: bool, key: u64, original: u64) {
    let selected = window_drop_target(held, &key, original);
    let committed = window_drop_target(false, &7u64, 23);
    let live = window_drop_target(true, &9u64, 24);
    assert((selected is Some) == held && (selected is Some ==> selected->Some_0 == (&key, original)) && committed is None && live == Some((&9u64, 24))); // checks window_drop_target_rule with check_window_drop_target_rule in window_reservations_are_keyed_and_expire_together
}

pub fn check_cooldown_remaining_rule(seconds: u64, nanos: u32) {
    let expired = cooldown_remaining(None);
    let exact = cooldown_remaining(Some((0, 0)));
    let subsecond = cooldown_remaining(Some((0, 1)));
    let sampled = cooldown_remaining(Some((seconds, nanos)));
    assert(expired is None && exact is None && subsecond == Some(0)); // checks cooldown_remaining_rule with check_cooldown_remaining_rule in cooldowns_retain_live_slots_within_the_key_limit
    assert(seconds > 0 || nanos > 0 ==> sampled == Some(seconds));
}

pub fn check_cooldown_plan_rule(seconds: u64, occupied: usize, maximum: usize) {
    let known = cooldown_plan(None, true, occupied, maximum);
    let fresh = cooldown_plan(None, false, occupied, maximum);
    let live = cooldown_plan(Some(seconds), true, occupied, maximum);
    let full = cooldown_plan(None, false, 1, 1);
    let rounded = cooldown_plan(Some(2), true, 1, 1);
    let longest = cooldown_plan(Some(u64::MAX), true, 1, 1);
    assert(known is Hold && (fresh is Hold <==> occupied < maximum) && full is Capacity && (match live { CooldownPlan::Limited(wait) => wait >= seconds, _ => false }) && rounded == CooldownPlan::Limited(3) && longest == CooldownPlan::Limited(u64::MAX)); // checks cooldown_plan_rule with check_cooldown_plan_rule in cooldowns_retain_live_slots_within_the_key_limit
}

pub fn check_deadline_completion_rule(value: u64, reason: u64) {
    let complete = deadline_completion::<u64, u64>(Some(Ok(value)), Some(1));
    let late = deadline_completion::<u64, u64>(Some(Ok(11)), Some(0));
    let refused = deadline_completion::<u64, u64>(Some(Err(reason)), Some(0));
    let missing = deadline_completion::<u64, u64>(None, Some(4));
    let literal = deadline_completion::<u64, u64>(Some(Ok(17)), Some(1));
    let after_deadline = deadline_completion::<u64, u64>(Some(Ok(23)), None);
    assert(after_deadline == Err(CompletionRefusal::Deadline) && complete == Ok(value) && late == Err(CompletionRefusal::Deadline) && refused == Err(CompletionRefusal::Rejected(reason)) && missing == Err(CompletionRefusal::Deadline) && literal == Ok(17)); // checks deadline_completion_rule with check_deadline_completion_rule in staged_work_observes_the_strict_completion_deadline
}

pub fn check_lease_deadline_plan_rule(started: u64) {
    let actual = lease_deadline_plan(started);
    let literal = lease_deadline_plan(51u64);
    assert(actual.0 == started && actual.1 == 90 && literal == (51u64, 90u64)); // checks lease_deadline_plan_rule with check_lease_deadline_plan_rule in lease_batch_charges_literal_token_counts
}

pub fn check_cooldown_update_target_rule(row: Option<u64>, slot: usize) {
    let actual = cooldown_update_target(row, slot);
    let present = cooldown_update_target(Some(17u64), 1);
    let missing = cooldown_update_target::<u64>(None, 0);
    assert((actual is Some) == (row is Some) && (actual is Some ==> actual->Some_0 == (row->Some_0, slot)) && present == Some((17u64, 1usize)) && missing is None); // checks cooldown_update_target_rule with check_cooldown_update_target_rule in cooldowns_retain_live_slots_within_the_key_limit
}

pub fn check_lease_table_inputs_rule(capacity: usize, observer: u64, clock: u64) {
    let default = lease_table_inputs(None, 7u64, 12u64);
    let limited = lease_table_inputs(Some(0), 4u64, 10u64);
    let supplied = lease_table_inputs(Some(capacity), observer, clock);
    assert(default == (16_384usize, 7u64, 12u64) // checks lease_table_inputs_rule with check_lease_table_inputs_rule in lease::full_table_respects_in_flight_expiry_and_cleanup_cadence
        && limited == (0usize, 4u64, 10u64)
        && supplied == (capacity, observer, clock));
}

pub fn check_retained_byte_slice_rule(bytes: &[u8]) {
    let retained = retained_byte_slice(bytes);
    let example = retained_byte_slice(&[17u8, 3, 9]);
    assert(retained@ == bytes@ && example@ == seq![17u8, 3u8, 9u8]); // checks retained_byte_slice_rule with check_retained_byte_slice_rule in retained_body_keeps_the_permit_with_the_final_byte_owner
}

pub fn check_address_from_bits_rule(v4: u32, v6: u128) {
    let native4 = address_from_bits(Ok(v4));
    let native6 = address_from_bits(Err(v6));
    let example4 = address_from_bits(Ok(0x10203040));
    let example6 = address_from_bits(Err(0xffff10203040));
    assert(native4 == Address::V4(v4) && native6 == Address::V6(v6) // checks address_from_bits_rule with check_address_from_bits_rule in address_ranges_and_mapped_family
        && example4 == Address::V4(0x10203040) && example6 == Address::V6(0xffff10203040));
}

pub fn check_address_bits_rule(v4: u32, v6: u128) {
    let native4 = address_bits(Address::V4(v4));
    let native6 = address_bits(Address::V6(v6));
    let example4 = address_bits(Address::V4(0x10203040));
    let example6 = address_bits(Address::V6(0xffff10203040));
    assert(native4 == Ok(v4) && native6 == Err(v6) // checks address_bits_rule with check_address_bits_rule in address_ranges_and_mapped_family
        && example4 == Ok(0x10203040u32) && example6 == Err(0xffff10203040u128));
}

pub fn check_cooldown_size_rule(count: usize) {
    let observed = cooldown_size(count);
    let empty = cooldown_size(0);
    let filled = cooldown_size(19);
    assert(observed == count && empty == 0 && filled == 19); // checks cooldown_size_rule with check_cooldown_size_rule in cooldowns_retain_live_slots_within_the_key_limit
}

pub fn check_keyed_budget_inputs_rule<const N: usize>(
    quotas: [u32; N], interval: u64, ordinal: u64,
) {
    let supplied = keyed_budget_inputs(quotas, interval, ordinal);
    let literal = keyed_budget_inputs([90u32, 600u32], 256u64, 1u64);
    assert(supplied.0 == quotas && supplied.1 == interval && supplied.2 == ordinal // checks keyed_budget_inputs_rule with check_keyed_budget_inputs_rule in keyed_budgets_separate_keys_and_slots
        && literal.0@ == seq![90u32, 600u32] && literal.1 == 256 && literal.2 == 1);
}

pub fn check_stage_budget_inputs_rule<const N: usize>(
    credits: [usize; N], max_callers: usize,
) {
    let supplied = stage_budget_inputs(credits, max_callers);
    let literal = stage_budget_inputs([0usize, 12usize], 17);
    assert(supplied.0 == credits && supplied.1 == max_callers // checks stage_budget_inputs_rule with check_stage_budget_inputs_rule in admission_waiters_and_stage_refusal_order
        && literal.0@ == seq![0usize, 12usize] && literal.1 == 17);
}

pub fn check_initial_quota_window_rule() {
    let window = initial_quota_window();
    assert(window == 0); // checks initial_quota_window_rule with check_initial_quota_window_rule in window_reservations_are_keyed_and_expire_together
}

pub fn check_window_lock_rule(guard: u64, poison: u64) {
    let ready = window_lock::<u64, u64>(&Ok(guard));
    let recover = window_lock::<u64, u64>(&Err(poison));
    let literal = window_lock::<u64, u64>(&Err(17));
    assert(!ready && recover && literal); // checks window_lock_rule with check_window_lock_rule in poisoned_window_reuses_the_original_reservations
}

}

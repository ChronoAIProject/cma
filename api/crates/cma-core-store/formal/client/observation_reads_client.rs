use cma_core_store::agent_observation_lease::observer::rules::*;
use vstd::prelude::*;

verus! {

fn only_a_member_serves_a_cohort_within_its_limits() {
    let one = cohort_admitted(true, 1, 1, 100);
    let full = cohort_admitted(true, 100, 1, 100);
    let empty = cohort_admitted(true, 0, 1, 100);
    let over = cohort_admitted(true, 101, 1, 100);
    let left = cohort_admitted(false, 1, 1, 100);
    assert(one && full && !empty && !over && !left); // checks reading_cohort_rule with observation_reads_client::only_a_member_serves_a_cohort_within_its_limits in observation_reads::only_a_member_serves_a_cohort_within_its_limits
}

fn a_retained_custody_is_read_in_its_order() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let live = retained_custody("a", "a", 1001, 1000);
    let ended = retained_custody("a", "a", 1000, 1000);
    let other = retained_custody("bb", "a", 1000, 1000);
    assert(live == RetainedCustody::Live && ended == RetainedCustody::Ended && other == RetainedCustody::Other); // checks reading_retained_rule with observation_reads_client::a_retained_custody_is_read_in_its_order in observation_reads::a_retained_custody_is_read_in_its_order
}

fn only_an_acquiring_read_renews() {
    let renews = renews_first(true, true);
    let early = renews_first(true, false);
    let forwarded = renews_first(false, true);
    assert(renews && !early && !forwarded); // checks reading_renewal_rule with observation_reads_client::only_an_acquiring_read_renews in observation_reads::only_an_acquiring_read_renews
}

fn a_forwarded_read_never_acquires() {
    let forwarded = route_step(false, RouteSeen::MemberMissing);
    let absent = route_step(false, RouteSeen::NoLiveCustody);
    let first = route_step(true, RouteSeen::NoLiveCustody);
    let replaced = route_step(true, RouteSeen::MemberMissing);
    let served = route_step(true, RouteSeen::Served);
    let refused = route_step(true, RouteSeen::Refused);
    assert(forwarded == RouteStep::Answer && absent == RouteStep::Answer && first == RouteStep::Acquire && replaced == RouteStep::Replace && served == RouteStep::Answer && refused == RouteStep::Answer); // checks reading_route_rule with observation_reads_client::a_forwarded_read_never_acquires in observation_reads::a_forwarded_read_never_acquires
}

fn the_native_owner_reads_before_the_preferred_member() {
    let owner = reading_member(Some(1u8), Some(2u8));
    let preferred = reading_member(None::<u8>, Some(2u8));
    let none = reading_member(None::<u8>, None::<u8>);
    assert(owner == Some(1u8) && preferred == Some(2u8) && none is None); // checks reading_member_rule with observation_reads_client::the_native_owner_reads_before_the_preferred_member in observation_reads::the_native_owner_reads_before_the_preferred_member
}

fn an_agent_is_compared_with_its_creation() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let same = same_incarnation(Some("a"), "a");
    let other = same_incarnation(Some("bb"), "a");
    let missing = same_incarnation(None, "a");
    assert(same && !other && !missing); // checks reading_incarnation_rule with observation_reads_client::an_agent_is_compared_with_its_creation in observation_reads::an_agent_is_compared_with_its_creation
}

fn a_token_is_compared_in_every_field() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let token = TokenFacts { agent: "a", created_at: "a", instance: "a", epoch: 3 };
    let same = same_token(token, token);
    let agent = same_token(TokenFacts { agent: "bb", ..token }, token);
    let created = same_token(TokenFacts { created_at: "bb", ..token }, token);
    let instance = same_token(TokenFacts { instance: "bb", ..token }, token);
    let epoch = same_token(TokenFacts { epoch: 4, ..token }, token);
    assert(same && !agent && !created && !instance && !epoch); // checks reading_token_rule with observation_reads_client::a_token_is_compared_in_every_field in observation_reads::a_token_is_compared_in_every_field
}

fn a_replaced_custody_is_reported() {
    let token = TokenFacts { agent: "a", created_at: "a", instance: "a", epoch: 3 };
    let next = TokenFacts { epoch: 4, ..token };
    let first = custody_reselected(None, token);
    let same = custody_reselected(Some(token), token);
    let replaced = custody_reselected(Some(token), next);
    assert(!first && !same && replaced); // checks reading_reselected_rule with observation_reads_client::a_replaced_custody_is_reported in observation_reads::a_replaced_custody_is_reported
}

fn a_peer_token_is_refused() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let own = TokenFacts { agent: "a", created_at: "a", instance: "a", epoch: 3 };
    let peer = TokenFacts { instance: "bb", ..own };
    let all = [own, own];
    let all: &[TokenFacts<'_>] = &all;
    assert(all@[0] == own && all@[1] == own);
    let mixed = [own, peer];
    let mixed: &[TokenFacts<'_>] = &mixed;
    assert(mixed@[0] == own && mixed@[1] == peer);
    let owned = own_cohort(all, "a");
    let refused = own_cohort(mixed, "a");
    assert(owned && !refused); // checks reading_own_rule with observation_reads_client::a_peer_token_is_refused in observation_reads::a_peer_token_is_refused
}

fn a_name_is_found_at_its_first_position(first: String, second: String, third: String)
    requires first@ == "a"@, second@ == "bb"@, third@ == "bb"@,
{
    proof { reveal_strlit("a"); reveal_strlit("bb"); reveal_strlit("ccc"); }
    let names = [first, second, third];
    let names: &[String] = &names;
    assert(names@[0]@ == "a"@ && names@[1]@ == "bb"@ && names@[2]@ == "bb"@);
    let found = listed_at(names, "bb");
    let missing = listed_at(names, "ccc");
    assert(found == Some(1usize) && missing is None); // checks reading_position_rule with observation_reads_client::a_name_is_found_at_its_first_position in observation_reads::a_name_is_found_at_its_first_position
}

fn a_refresh_reads_only_its_own_claim() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let token = TokenFacts { agent: "a", created_at: "a", instance: "a", epoch: 3 };
    let stored = CustodyFacts { token, round: "a", expires: 1001, now: 1000 };
    let claimed = claimed_custody(Some(stored), token, "a");
    let ended = claimed_custody(Some(CustodyFacts { expires: 1000, ..stored }), token, "a");
    let round = claimed_custody(Some(stored), token, "bb");
    let other = claimed_custody(Some(stored), TokenFacts { epoch: 4, ..token }, "a");
    let missing = claimed_custody(None, token, "a");
    assert(claimed && !ended && !round && !other && !missing); // checks reading_claimed_rule with observation_reads_client::a_refresh_reads_only_its_own_claim in observation_reads::a_refresh_reads_only_its_own_claim
}

fn every_asked_agent_is_answered() {
    let all = complete_cohort(2, 2);
    let fewer = complete_cohort(2, 1);
    let more = complete_cohort(2, 3);
    assert(all && !fewer && !more); // checks reading_complete_rule with observation_reads_client::every_asked_agent_is_answered in observation_reads::every_asked_agent_is_answered
}

fn a_refresh_answers_every_token() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let token = TokenFacts { agent: "a", created_at: "a", instance: "a", epoch: 3 };
    let stored = CustodyFacts { token, round: "a", expires: 9000, now: 1000 };
    let expired = refresh_step(None, "a", true);
    let read = refresh_step(Some(stored), "a", true);
    let missing = refresh_step(Some(stored), "a", false);
    let kept = refresh_step(Some(stored), "bb", false);
    let ended = refresh_step(Some(CustodyFacts { expires: 999, ..stored }), "bb", false);
    let longest = refresh_step(Some(CustodyFacts { expires: 9223372036854775807, now: -1, ..stored }), "a", true);
    assert(expired == RefreshStep::Expired && read == RefreshStep::Read(8000) && missing == RefreshStep::Missing && kept == RefreshStep::Kept(8000) && ended == RefreshStep::Kept(0) && longest == RefreshStep::Read(9223372036854775807)); // checks reading_refresh_rule with observation_reads_client::a_refresh_answers_every_token in observation_reads::a_refresh_answers_every_token
}

fn only_held_custody_is_released() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let token = TokenFacts { agent: "a", created_at: "a", instance: "a", epoch: 3 };
    let held = custody_current(Some(token), token, "a");
    let peer = custody_current(Some(token), token, "bb");
    let changed = custody_current(Some(TokenFacts { epoch: 4, ..token }), token, "a");
    let missing = custody_current(None, token, "a");
    assert(held && !peer && !changed && !missing); // checks reading_current_rule with observation_reads_client::only_held_custody_is_released in observation_reads::only_held_custody_is_released
}

fn a_page_of_commands_has_a_budget() {
    let within = bytes_within(3, 4, 7);
    let over = bytes_within(3, 5, 7);
    let most = bytes_within(1, usize::MAX, 7);
    assert(within == Some(7usize) && over is None && most is None); // checks reading_budget_rule with observation_reads_client::a_page_of_commands_has_a_budget in observation_reads::a_page_of_commands_has_a_budget
}

}

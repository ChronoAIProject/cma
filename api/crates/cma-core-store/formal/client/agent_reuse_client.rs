use cma_core_store::agent_admission::reuse::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn a_wish_comes_before_the_origin() {
    use ReuseMode::{Filled, Prepared, Requested};
    let wished = reuse_mode(true, ReuseOrigin::Other);
    let trigger = reuse_mode(false, ReuseOrigin::Trigger);
    let profile = reuse_mode(false, ReuseOrigin::Profile);
    let other = reuse_mode(false, ReuseOrigin::Other);
    assert(wished == Some(Requested) && trigger == Some(Prepared) && profile == Some(Filled) && other is None); // checks reuse_mode_rule with agent_reuse_client::a_wish_comes_before_the_origin in agent_reuse::every_origin_has_its_way_to_an_agent
}

fn only_a_prepared_agent_must_be_unused() {
    let prepared = must_be_unused(ReuseMode::Prepared);
    let requested = must_be_unused(ReuseMode::Requested);
    let filled = must_be_unused(ReuseMode::Filled);
    assert(prepared && !requested && !filled); // checks reuse_unused_rule with agent_reuse_client::only_a_prepared_agent_must_be_unused in agent_reuse::a_prepared_agent_is_taken_only_unused
}

fn a_used_agent_is_turned_away_only_when_prepared() {
    let used = turns_used_away(ReuseMode::Prepared, true);
    let unused = turns_used_away(ReuseMode::Prepared, false);
    let requested = turns_used_away(ReuseMode::Requested, true);
    let filled = turns_used_away(ReuseMode::Filled, true);
    assert(used && !unused && !requested && !filled); // checks reuse_used_rule with agent_reuse_client::a_used_agent_is_turned_away_only_when_prepared in agent_reuse::a_prepared_agent_is_taken_only_unused
}

fn a_message_stays_only_on_its_path() {
    let bound = message_step(AgentStatus::Ready, true);
    let free = message_step(AgentStatus::Starting, false);
    assert(bound.settles && bound.keeps && !free.settles && !free.keeps); // checks reuse_message_rule with agent_reuse_client::a_message_stays_only_on_its_path in agent_reuse::a_new_message_settles_a_ready_agent_and_stays_on_its_path
}

fn a_filled_place_changes_no_parent() {
    let requested = advances_parents(ReuseMode::Requested);
    let prepared = advances_parents(ReuseMode::Prepared);
    let filled = advances_parents(ReuseMode::Filled);
    assert(requested && prepared && !filled); // checks reuse_parents_rule with agent_reuse_client::a_filled_place_changes_no_parent in agent_reuse::a_filled_place_writes_a_binding_only_with_a_publication
}

fn a_publication_always_has_a_binding() {
    let plain = needs_binding(ReuseMode::Filled, false);
    let published = needs_binding(ReuseMode::Filled, true);
    let requested = needs_binding(ReuseMode::Requested, false);
    assert(!plain && published && requested); // checks reuse_binding_needed_rule with agent_reuse_client::a_publication_always_has_a_binding in agent_reuse::a_filled_place_writes_a_binding_only_with_a_publication
}

fn only_the_second_version_names_a_publication() {
    let plain = binding_version(false);
    let published = binding_version(true);
    assert(plain == 1 && published == 2); // checks reuse_binding_version_rule with agent_reuse_client::only_the_second_version_names_a_publication in agent_reuse::a_binding_is_read_back_by_its_own_request
}

fn a_reuse_is_reported_with_its_own_publication() {
    let published = reuse_report(Some(7u64));
    let standing = reuse_report(None::<u64>);
    assert(published == ReuseReport::Published(7u64) && standing == ReuseReport::<u64>::Standing); // checks reuse_report_rule with agent_reuse_client::a_reuse_is_reported_with_its_own_publication in agent_reuse::a_publication_makes_a_reused_receipt
}

fn each_way_of_reuse_asks_for_its_own_agents() {
    let requested = candidate_terms(ReuseMode::Requested);
    let prepared = candidate_terms(ReuseMode::Prepared);
    let filled = candidate_terms(ReuseMode::Filled);
    assert(requested == (CandidateTerms { running: true, origin: CandidateOrigin::Any, preparation: Preparation::Unasked, silent: false }) && prepared == (CandidateTerms { running: true, origin: CandidateOrigin::Profile, preparation: Preparation::Warm, silent: true }) && filled == (CandidateTerms { running: false, origin: CandidateOrigin::Trigger, preparation: Preparation::WarmOrPlaced, silent: false })); // checks reuse_candidate_rule with agent_reuse_client::each_way_of_reuse_asks_for_its_own_agents in agent_reuse::every_way_of_reuse_has_its_own_candidates
}

fn an_origin_is_searched_by_its_stored_name() {
    let any = origin_name(CandidateOrigin::Any);
    let profile = origin_name(CandidateOrigin::Profile);
    let trigger = origin_name(CandidateOrigin::Trigger);
    assert(any is None && profile is Some && profile->Some_0@ == "workspace_profile"@ && trigger is Some && trigger->Some_0@ == "trigger"@); // checks reuse_origin_name_rule with agent_reuse_client::an_origin_is_searched_by_its_stored_name in agent_reuse::an_origin_is_searched_by_its_stored_name
}

} // verus!

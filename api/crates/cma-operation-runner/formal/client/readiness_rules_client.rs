use cma_operation_runner::agent_ownership::readiness_rules::{
    claim_may_be_tracked, deadline_is_ahead, earliest_end, grant_may_read_view, grant_view,
    legacy_heartbeat_step, lifecycle_publication, lifecycle_reply, local_lease_ended_first,
    membership_has_expired, planned_stop_is_live, prompt_may_wait, renewal_member,
    routing_has_changed, sample_age_ms, view_publication,
};
use cma_operation_runner::agent_ownership::HeartbeatError as StoreTimeout;
use cma_operation_runner::agent_ownership::coordinator_lifecycle::Lifecycle as ProcessState;
use cma_operation_runner::agent_ownership::readiness_rules::{
    agent_is_untracked, heartbeat_answer, heartbeat_refused_as, maintenance_has_ended,
};
use cma_operation_runner::ownership::RenewalMemberState as RenewingMember;
use cma_sandbox_domain::ownership::OwnershipError as HeartbeatRefusal;

verus! {

pub fn check_member_readiness() {
    let stops = planned_stop_is_live(true, false, false, 1);
    let ended = planned_stop_is_live(true, false, false, 0);
    let contained = planned_stop_is_live(true, true, false, 1);
    assert(stops && !ended && !contained); // checks live_planned_stop_result with check_member_readiness in readiness_rules::a_planned_stop_counts_only_before_expiry
    let expired = membership_has_expired(Some(0));
    let unregistered = membership_has_expired(None);
    let running = membership_has_expired(Some(1));
    assert(expired && !unregistered && !running); // checks expired_membership_result with check_member_readiness in readiness_rules::only_a_registered_member_expires
    let waits = prompt_may_wait(true, true, false, Some(1));
    let held = prompt_may_wait(true, true, true, Some(1));
    let blind = prompt_may_wait(true, true, false, None);
    let late = prompt_may_wait(true, true, false, Some(0));
    assert(waits && !held && !blind && !late); // checks waiting_prompt_result with check_member_readiness in readiness_rules::a_prompt_waits_only_on_a_live_view_without_a_slot
    let age = sample_age_ms(9_223_372_036_854_775_808);
    assert(age == 9_223_372_036_854_775_807); // checks sample_age_result with check_member_readiness in readiness_rules::a_sample_age_stops_at_the_largest_value
    let ahead = deadline_is_ahead(Some(1));
    let over = deadline_is_ahead(Some(0));
    let unknown = deadline_is_ahead(None);
    assert(ahead && !over && !unknown); // checks known_deadline_result with check_member_readiness in readiness_rules::only_a_known_deadline_is_ahead
    let expired_member = renewal_member(false, 0, false, false, false);
    let failed_member = renewal_member(true, 1, false, false, false);
    let draining_member = renewal_member(false, 1, true, true, true);
    assert(expired_member is Unavailable && failed_member is Unavailable && draining_member == RenewingMember::Draining { planned_legacy_stop: false, obsolete: true }); // checks renewal_member_result with check_member_readiness in readiness_rules::a_member_renews_its_owners_only_while_it_serves
}

pub fn check_member_heartbeat() {
    let first = local_lease_ended_first(1, 0, Some(&StoreTimeout::Deadline));
    let later = local_lease_ended_first(0, 0, Some(&StoreTimeout::Deadline));
    let answered = local_lease_ended_first(1, 0, None);
    assert(first && !later && !answered); // checks local_lease_first_result with check_member_heartbeat in readiness_rules::a_timeout_is_charged_to_the_lease_that_ended_first
    let extends = legacy_heartbeat_step(false, false, false, 1);
    let stops = legacy_heartbeat_step(true, false, false, 1);
    let contained = legacy_heartbeat_step(true, true, false, 1);
    let ended = legacy_heartbeat_step(false, false, false, 0);
    assert(extends is Extend && stops is Stop && contained is Refuse && ended is Refuse); // checks legacy_heartbeat_step_result with check_member_heartbeat in readiness_rules::a_heartbeat_extends_only_a_running_member
    let older = view_publication(1, false);
    let same = view_publication(0, false);
    let draining = view_publication(1, true);
    assert(older is Suppress && same is Publish && draining is CheckOnly); // checks view_publication_result with check_member_heartbeat in readiness_rules::a_drain_checks_a_sample_without_publishing_it
    let ends: [i128; 3] = [5, 3, 3];
    let first_end = earliest_end(&ends);
    let none = earliest_end(&[]);
    assert(ends@[0] == 5 && ends@[1] == 3 && ends@[2] == 3);
    assert(first_end == Some(1usize) && none is None); // checks earliest_end_result with check_member_heartbeat in readiness_rules::a_view_ends_with_the_first_lease
}

pub fn check_member_routing() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let one: [&str; 1] = ["a"];
    let other: [&str; 1] = ["b"];
    assert(one@[0]@ == "a"@ && other@[0]@ == "b"@);
    let moved = routing_has_changed(true, Some(&one), &other);
    let same = routing_has_changed(true, Some(&one), &one);
    let new = routing_has_changed(true, None, &one);
    let dead = routing_has_changed(false, None, &one);
    assert(moved && !same && new && !dead); // checks routing_change_result with check_member_routing in readiness_rules::routing_changes_only_with_other_eligible_members
    let gone = grant_view(false, Some(9), 1);
    let enough = grant_view(true, Some(2), 1);
    let equal = grant_view(true, Some(1), 1);
    assert(gone is Refuse && enough is Reuse && equal is Refresh); // checks grant_view_result with check_member_routing in readiness_rules::a_grant_reuses_only_a_view_beyond_its_minimum
    let skipped = grant_may_read_view(Some(false));
    let renewed = grant_may_read_view(Some(true));
    let read = grant_may_read_view(None);
    assert(!skipped && renewed && read); // checks final_view_read_result with check_member_routing in readiness_rules::a_skipped_member_renewal_ends_the_grant
    let owned = claim_may_be_tracked("a", "a", true);
    let foreign = claim_may_be_tracked("b", "a", true);
    let idle = claim_may_be_tracked("a", "a", false);
    assert(owned && !foreign && !idle); // checks tracked_claim_result with check_member_routing in readiness_rules::only_the_serving_owner_tracks_a_claim
    let unknown = lifecycle_reply(false, false);
    let twice = lifecycle_reply(true, true);
    let single = lifecycle_reply(true, false);
    assert(unknown is Unsubmitted && twice is Repeated && single is First); // checks lifecycle_reply_result with check_member_routing in readiness_rules::a_reply_names_a_submitted_claim_once
    let replaced = lifecycle_publication(false, true, true);
    let changed = lifecycle_publication(true, false, true);
    let silent = lifecycle_publication(true, true, false);
    let confirmed = lifecycle_publication(true, true, true);
    assert(replaced is Keep && changed is Keep && silent is Withdraw && confirmed is Confirm); // checks lifecycle_publication_result with check_member_routing in readiness_rules::a_missing_reply_withdraws_only_the_captured_claim
}

pub fn check_process_and_slots() {
    let serves = maintenance_has_ended(ProcessState::Serving);
    let drains = maintenance_has_ended(ProcessState::Draining);
    let fails = maintenance_has_ended(ProcessState::Failed);
    assert(!serves && drains && fails); // checks ended_maintenance_result with check_process_and_slots in readiness_rules::a_drain_and_a_failure_end_the_maintenance
    let free = agent_is_untracked("a", None);
    let held = agent_is_untracked("a", Some("a"));
    assert(free && !held); // checks untracked_agent_result with check_process_and_slots in readiness_rules::an_occupied_slot_is_never_untracked
}

pub fn check_heartbeat_end(message: String) {
    let kept = heartbeat_answer(Some(Ok::<u8, StoreTimeout>(7)));
    let refused = heartbeat_answer(Some(Err::<u8, StoreTimeout>(StoreTimeout::Store(HeartbeatRefusal::Stale))));
    let late = heartbeat_answer::<u8>(None);
    assert(kept == Ok::<u8, StoreTimeout>(7) && refused == Err::<u8, StoreTimeout>(StoreTimeout::Store(HeartbeatRefusal::Stale)) && late == Err::<u8, StoreTimeout>(StoreTimeout::Deadline)); // checks heartbeat_answer_result with check_heartbeat_end in readiness_rules::a_heartbeat_without_an_answer_passed_its_deadline
    let passed = heartbeat_refused_as(StoreTimeout::Deadline, message);
    let stale = heartbeat_refused_as(StoreTimeout::Store(HeartbeatRefusal::Stale), String::new());
    assert(passed == HeartbeatRefusal::Unavailable(message) && stale is Stale); // checks heartbeat_refused_as_result with check_heartbeat_end in readiness_rules::a_passed_deadline_is_an_unavailable_store
}

}

use cma_operation_runner::agent_ownership::{
    coordinator_rules::{
        acquisition_is_deferred, acquisition_is_traced, another_member_is_preferred, cleanup_is_due,
        defer_idle_prompt, preference_parent, waits_for_agent_turn,
        failures_are_contained, handoff_is_considered, local_authority_counts,
        maintenance_point, retirement_source, rotation_index, MaintenancePoint,
    },
    MaintenancePolicy as FailurePolicy, RetirementIntent as EndIntent, Validity as EndedValidity,
};

verus! {

pub fn check_coordinator_steps() {
    let contain = failures_are_contained(FailurePolicy::ContainFailures);
    let legacy = failures_are_contained(FailurePolicy::Legacy);
    assert(contain && !legacy); // checks contained_failures_result with check_coordinator_steps in coordinator_rules::only_the_containment_policy_contains_failures
    let on = maintenance_point(true, false);
    let stop = maintenance_point(false, true);
    let fail = maintenance_point(false, false);
    assert(on is Continue && stop is Stop && fail is Fail); // checks maintenance_point_result with check_coordinator_steps in coordinator_rules::a_step_without_a_serving_member_stops_or_fails
    let running = acquisition_is_deferred(Some(true), 0);
    let settled = acquisition_is_deferred(Some(false), 3);
    let skipped = acquisition_is_deferred(None, 1);
    let fresh = acquisition_is_deferred(None, 0);
    assert(running && !settled && skipped && !fresh); // checks deferred_acquisition_result with check_coordinator_steps in coordinator_rules::only_a_running_write_or_a_skipped_heartbeat_defers
    let traced = acquisition_is_traced(1, true, true);
    let unnamed = acquisition_is_traced(0, true, true);
    let foreign = acquisition_is_traced(1, false, true);
    let off = acquisition_is_traced(1, true, false);
    assert(traced && !unnamed && !foreign && !off); // checks traced_acquisition_result with check_coordinator_steps in coordinator_rules::only_a_named_request_about_the_same_agent_is_traced
    let local = local_authority_counts(true, true);
    let idle = local_authority_counts(false, true);
    let ended = local_authority_counts(true, false);
    assert(local && !idle && !ended); // checks local_authority_result with check_coordinator_steps in coordinator_rules::only_a_serving_member_hands_out_a_current_authority
}

pub fn check_coordinator_pages() {
    let first = rotation_index(3, 1, 5);
    let wrapped = rotation_index(3, 2, 5);
    let empty = rotation_index(0, 0, 0);
    assert(first == Some(4usize) && wrapped == Some(0usize) && empty is None); // checks rotation_index_result with check_coordinator_pages in coordinator_rules::a_pass_names_every_entry_once
    let own = handoff_is_considered(true, false);
    let retiring = handoff_is_considered(true, true);
    let expired = handoff_is_considered(false, false);
    assert(own && !retiring && !expired); // checks considered_handoff_result with check_coordinator_pages in coordinator_rules::only_a_current_owner_that_stays_is_considered
    let nobody = another_member_is_preferred(None, "a");
    let full = another_member_is_preferred(Some(("b", false)), "a");
    let same = another_member_is_preferred(Some(("a", true)), "a");
    assert(!nobody && !full && !same); // checks preferred_elsewhere_result with check_coordinator_pages in coordinator_rules::only_another_member_with_room_is_preferred
    let pending = cleanup_is_due(true, true, false);
    let cancelled = cleanup_is_due(true, false, true);
    let receiver = cleanup_is_due(false, false, true);
    let retired = cleanup_is_due(false, true, false);
    assert(pending && !cancelled && receiver && !retired); // checks cleanup_due_result with check_coordinator_pages in coordinator_rules::the_policy_names_what_asks_for_cleanup
    let live = retirement_source(EndedValidity::Live { until: 5u64, heartbeat_mark: None });
    let revoked = retirement_source::<u64>(EndedValidity::Revoked("cause"));
    let idle = retirement_source::<u64>(EndedValidity::Retiring { intent: EndIntent::Inactive });
    let early = retirement_source::<u64>(EndedValidity::Unpublished);
    assert(live is None && revoked is Some && idle is Some && idle->Some_0@ == "inactive"@ && early is Some && early->Some_0@ == "unpublished"@); // checks retirement_source_result with check_coordinator_pages in coordinator_rules::every_ended_authority_keeps_its_source
}

pub fn check_waits_for_agent_turn() {
    let followup = waits_for_agent_turn(false, true, false, false);
    let first = waits_for_agent_turn(false, false, true, false);
    let interrupt = waits_for_agent_turn(false, false, false, true);
    let other = waits_for_agent_turn(false, false, false, false);
    let dispatched = waits_for_agent_turn(true, true, false, false);
    assert(followup && first && interrupt && !other && !dispatched); // checks waits_for_agent_turn_result with check_waits_for_agent_turn in coordinator_rules::only_undispatched_turn_commands_wait
}

pub fn check_defer_idle_prompt() {
    let deferred = defer_idle_prompt(true, None, true, Some(true));
    let ended = defer_idle_prompt(false, None, true, Some(true));
    let working = defer_idle_prompt(true, Some(3), true, Some(true));
    let owned = defer_idle_prompt(true, None, false, Some(true));
    let unknown = defer_idle_prompt(true, None, true, None);
    let local = defer_idle_prompt(true, None, true, Some(false));
    assert(deferred && !ended && !working && !owned && !unknown && !local); // checks defer_idle_prompt_result with check_defer_idle_prompt in coordinator_rules::a_prompt_waits_only_for_another_preferred_member
}

pub fn check_preference_parent() {
    let parent = 71u64;
    let read = preference_parent(true, None, true, Some(&parent));
    let ended = preference_parent(false, None, true, Some(&parent));
    let working = preference_parent(true, Some(3), true, Some(&parent));
    let owned = preference_parent(true, None, false, Some(&parent));
    let missing = preference_parent::<u64>(true, None, true, None);
    assert(read == Some(&parent) && ended is None && working is None && owned is None && missing is None); // checks preference_parent_result with check_preference_parent in coordinator_rules::only_an_idle_unowned_agent_reads_its_parent_preference
}

}

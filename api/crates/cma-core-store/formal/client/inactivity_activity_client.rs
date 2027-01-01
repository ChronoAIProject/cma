use cma_core_store::sandbox_storage::inactivity_activity::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_activity_capture_agent(live: bool, agent: u64) {
    let actual = activity_capture_agent(live, agent);
    let first = activity_capture_agent(true, 77u64);
    let stopped = activity_capture_agent(false, 72u64);
    assert(actual == (if live { Some(agent) } else { None }) && first == Some(77) && stopped is None); // checks activity_capture_agent_rule with inactivity_activity_client::check_activity_capture_agent in inactivity_activity::capture_selects_only_the_original_live_agent
}

pub fn check_scoped_activity() {
    let original = (10u64, None::<u64>);
    let expected = 10u64;
    let foreign = 11u64;
    let equal = |a: &u64, b: &u64| -> (matches: bool)
        ensures matches == (*a == *b)
    { *a == *b };
    let same = scoped_activity(Some(&original), &expected, equal);
    let changed = scoped_activity(Some(&original), &foreign, equal);
    let absent = scoped_activity(None::<&(u64, Option<u64>)>, &expected, |a: &u64, b: &u64| -> bool requires false, { true });
    assert(same == Ok(Some(&None::<u64>)) && changed is Err && absent == Ok(None)); // checks scoped_activity_rule with inactivity_activity_client::check_scoped_activity in inactivity_activity::only_the_original_agent_can_reuse_an_empty_captured_head
}

/// The same capture has one result.
proof fn a_captured_activity_has_one_result<'a, A, E, F: Fn(&'a A, &'a A) -> bool>(
    observed: Option<&'a (A, E)>, agent: &'a A, equal: F, one: Result<Option<&'a E>, ChangedAgent>, other: Result<Option<&'a E>, ChangedAgent>,
)
    requires
        captured_activity_answers(observed, agent, equal),
        scoped_activity_rule(observed, agent, equal, one),
        scoped_activity_rule(observed, agent, equal, other),
    ensures
        one == other,
{
}

}

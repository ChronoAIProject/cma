use cma_sandbox_ops::agent_worker::startup_publication::first_ready_completion;

verus! {
pub fn check_first_ready_completion_rule(timestamp: Option<&str>) {
    let first = first_ready_completion(timestamp);
    let missing = first_ready_completion(None);
    let present_empty = first_ready_completion(Some(""));
    assert((first <==> timestamp is None) && missing && !present_empty); // checks first_ready_completion_rule with startup_publication::check_first_ready_completion_rule in startup_publication::already_ready_does_not_take_phases_or_schedule
}
}

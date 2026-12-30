use cma_sandbox_domain::{first_message_shape::FirstMessageDelivery, status::AgentStatus};
use cma_trigger::rules::{
    worker_agent_effect_reused, worker_agent_existing_conversation, worker_agent_previous_message,
    worker_agent_previous_origin, worker_agent_wait_action, worker_agent_wait_target, AgentWaitAction,
};
use vstd::prelude::*;

verus! {

pub fn check_worker_agent_existing_conversation(input_bound: bool, command_recorded: bool) {
    let bound = worker_agent_existing_conversation(true, true, false);
    assert(!bound); // checks worker_agent_existing_conversation_result with check_worker_agent_existing_conversation in worker_previous_message_requires_unbound_custody
    let unbound = worker_agent_existing_conversation(true, false, false);
    assert(unbound);
    let actual = worker_agent_existing_conversation(true, input_bound, command_recorded);
    assert(actual == !(input_bound || command_recorded));
}

pub fn check_worker_agent_previous_message(state: FirstMessageDelivery) {
    let proven = worker_agent_previous_message(true, FirstMessageDelivery::Queued, true, false, false);
    assert(!proven); // checks worker_agent_previous_message_result with check_worker_agent_previous_message in worker_previous_message_requires_unbound_custody
    let queued = worker_agent_previous_message(true, FirstMessageDelivery::Queued, false, false, false);
    assert(queued);
    let actual = worker_agent_previous_message(true, state, false, false, false);
    assert(actual == (state is Queued));
}

pub fn check_worker_agent_previous_origin(origin: Option<&str>, launch: &str) {
    let missing = worker_agent_previous_origin(None, "lch_here");
    assert(!missing); // checks worker_agent_previous_origin_result with check_worker_agent_previous_origin in worker_previous_message_requires_another_known_launch
    assert("lch_before"@ != "lch_here"@) by(compute);
    let previous = worker_agent_previous_origin(Some("lch_before"), "lch_here");
    assert(previous);
    let same = worker_agent_previous_origin(Some("lch_here"), "lch_here");
    assert(!same);
    let actual = worker_agent_previous_origin(origin, launch);
    assert(actual ==> origin is Some && origin->0@ != launch@);
}

pub fn check_worker_agent_wait_target(assigned: Option<(u64, bool)>) {
    let retained = worker_agent_wait_target(true, Some((17u64, true)));
    assert(retained is None); // checks worker_agent_wait_target_result with check_worker_agent_wait_target in worker_agent_wait_needs_an_assignment_without_a_retained_effect
    let pending = worker_agent_wait_target(false, None::<(u64, bool)>);
    assert(pending is None);
    let created = worker_agent_wait_target(false, Some((17u64, false)));
    assert(created == Some((17u64, false)));
    let actual = worker_agent_wait_target(false, assigned);
    assert(actual == assigned);
}

pub fn check_worker_agent_wait_action(ready_at: Option<&str>) {
    let stopped_without_readiness = worker_agent_wait_action(AgentStatus::Stopped, None);
    assert(stopped_without_readiness == AgentWaitAction::FailTerminal); // checks worker_agent_wait_result with check_worker_agent_wait_action in worker_agent_wait_preserves_readiness_and_terminal_order
    let stopped_after_ready = worker_agent_wait_action(AgentStatus::Stopped, Some("now"));
    assert(stopped_after_ready == AgentWaitAction::RecordReady);
    let failed_after_ready = worker_agent_wait_action(AgentStatus::Failed, Some("now"));
    assert(failed_after_ready == AgentWaitAction::FailTerminal);
    let paused = worker_agent_wait_action(AgentStatus::Paused, ready_at);
    assert(paused == AgentWaitAction::Defer);
    let deleted = worker_agent_wait_action(AgentStatus::Deleted, ready_at);
    assert((deleted is RecordReady) == (ready_at is Some));
}

pub fn check_worker_agent_effect_reused(origin_launch: Option<&str>, launch: &str) {
    let original = worker_agent_effect_reused(Some("lch_here"), "lch_here");
    assert(!original); // checks worker_agent_effect_reused_result with check_worker_agent_effect_reused in worker_agent_effect_requires_the_exact_origin_launch
    assert("lch_other"@ != "lch_here"@) by(compute);
    let previous = worker_agent_effect_reused(Some("lch_other"), "lch_here");
    assert(previous);
    let external = worker_agent_effect_reused(None, "lch_here");
    assert(external);
    let actual = worker_agent_effect_reused(origin_launch, launch);
    assert(!actual ==> origin_launch is Some && origin_launch->0@ == launch@);
}

}

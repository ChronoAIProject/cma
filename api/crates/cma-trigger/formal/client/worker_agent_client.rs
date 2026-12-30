use cma_sandbox_domain::status::AgentStatus;
use cma_trigger::rules::{worker_agent_effect_reused, worker_agent_wait_action, AgentWaitAction};
use vstd::prelude::*;

verus! {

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

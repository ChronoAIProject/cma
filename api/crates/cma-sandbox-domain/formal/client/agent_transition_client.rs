use cma_sandbox_domain::agent_transition::{plan_agent_transition, AgentTransitionStamp, AgentTransitionState};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_transition_plan() {
    let missing_generation = AgentTransitionState {
        status: AgentStatus::Restarting, requested_stop_reason: None, conversation_id: Some("retained"),
        runtime_generation: None, ready_at: Some("earlier"), revision: 6,
    };
    let rejected = plan_agent_transition(missing_generation, AgentStatus::Ready, None);
    let ghost rejected_missing_context = match rejected {
        Err(SandboxModelError::InvalidValue { field }) => field@ == "agent.conversation_id"@,
        _ => false,
    };
    assert(rejected_missing_context); // checks agent_transition_plan_rule with agent_transition_client::check_transition_plan in agent_transition::ready_checks_context_after_edge_and_before_revision
    let retained_ready = AgentTransitionState {
        status: AgentStatus::Restarting, requested_stop_reason: None, conversation_id: Some("retained"),
        runtime_generation: Some(4), ready_at: Some("earlier"), revision: 6,
    };
    let accepted = plan_agent_transition(retained_ready, AgentStatus::Ready, None);
    assert(accepted == Ok((AgentStatus::Ready, 7, AgentTransitionStamp::Keep)));
    let first_ready = AgentTransitionState {
        status: AgentStatus::Starting, requested_stop_reason: None, conversation_id: Some("opened"),
        runtime_generation: Some(1), ready_at: None, revision: 0,
    };
    let accepted = plan_agent_transition(first_ready, AgentStatus::Ready, None);
    assert(accepted == Ok((AgentStatus::Ready, 1, AgentTransitionStamp::FirstReady)));
}

} // verus!

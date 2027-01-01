use cma_sandbox_domain::agent_transition::*;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::SandboxModelError;
use cma_types::resource_access::has_non_whitespace;
use vstd::prelude::*;

verus! {

pub fn check_runtime_effects(cleanup_debt: bool, ready_at: bool) {
    let effects = AgentRuntimeEffects {
        work_receipts: false,
        cleanup_debt,
        resolved_skills: false,
        warm_conversation_id: false,
        live_skills: false,
        conversation_id: false,
        runtime_generation: false,
        active_turn: false,
        operation: false,
        queued_messages: false,
        ready_at,
    };
    let absent = no_agent_runtime_effects(true, effects);
    let foreign = no_agent_runtime_effects(false, effects);
    let ghost exact = !foreign && (absent <==> !cleanup_debt && !ready_at);
    assert(exact); // checks agent_runtime_effects_rule with agent_transition_client::check_runtime_effects in agent_transition_cases::one_retained_effect_is_enough
}

pub fn check_agent_failure(status: AgentStatus, class: &str, detail: &str) {
    let result = admit_agent_failure(status, class, detail);
    let ghost admitted = status is Starting && has_non_whitespace(class@) && has_non_whitespace(detail@);
    let ghost refusal = SandboxModelError::InvalidValue { field: "agent.failure" };
    let ghost exact = result == if admitted { Ok(AgentStatus::Failed) } else { Err(refusal) };
    assert(exact); // checks agent_failure_rule with agent_transition_client::check_agent_failure in agent_transition_cases::only_a_starting_agent_with_a_stated_reason_fails
}

pub fn check_agent_revision(revision: u64) {
    let result = next_agent_revision(revision);
    let ghost refusal = SandboxModelError::InvalidValue { field: "agent.revision" };
    let ghost exact = result == if revision == u64::MAX { Err(refusal) } else { Ok((revision + 1) as u64) };
    assert(exact); // checks agent_revision_rule with agent_transition_client::check_agent_revision in agent_transition_cases::the_last_revision_cannot_advance
}

}

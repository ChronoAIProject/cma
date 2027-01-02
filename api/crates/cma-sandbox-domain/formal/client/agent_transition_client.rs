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

pub fn check_agent_failure_write(class: &str, detail: &str)
    requires has_non_whitespace(class@), has_non_whitespace(detail@),
{
    let refusal = agent_failure_write(AgentStatus::Ready, class, detail, u64::MAX);
    let partial = agent_failure_write(AgentStatus::Starting, class, detail, u64::MAX);
    let full = agent_failure_write(AgentStatus::Starting, class, detail, 7);
    let ghost exact = refusal == Err(SandboxModelError::InvalidValue { field: "agent.failure" })
        && partial == Ok((AgentStatus::Failed, Err(SandboxModelError::InvalidValue { field: "agent.revision" })))
        && full == Ok((AgentStatus::Failed, Ok(8)));
    assert(exact); // checks agent_failure_write_result as agent_failure_write_result with agent_transition_client::check_agent_failure_write in agent_transition_cases::admitted_failure_keeps_its_partial_write_on_revision_overflow
}

pub fn check_agent_work_settlement(ready_at: String) {
    let ghost old = ready_at@;
    let settled = agent_work_settlement::<u64>(ready_at);
    let ghost exact = settled.ready_at@ == old && settled.attempts == 0
        && settled.lease is None && settled.cleanup_not_before is None && settled.op_lease is None;
    assert(exact); // checks agent_work_settlement_result as agent_work_settlement_result with agent_transition_client::check_agent_work_settlement in agent_transition_cases::settle_clears_custody_and_preserves_the_supplied_time
}

}

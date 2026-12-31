use cma_sandbox_domain::agent::AgentOrigin;
use cma_sandbox_domain::agent_transition::{no_agent_runtime_effects, AgentRuntimeEffects};
use cma_sandbox_domain::agent_transition::{plan_agent_transition, AgentTransitionStamp, AgentTransitionState};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::SandboxModelError;
use cma_sandbox_domain::agent_transition::{admit_agent_failure, next_agent_revision};
use cma_types::resource_access::has_non_whitespace;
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

pub fn check_agent_runtime_effects() {
    let lifecycle = AgentOrigin::Lifecycle { operation_id: "original".to_owned() };
    let empty = AgentRuntimeEffects {
        work_receipts: false,
        cleanup_debt: false,
        resolved_skills: false,
        warm_conversation_id: false,
        live_skills: false,
        conversation_id: false,
        runtime_generation: false,
        active_turn: false,
        operation: false,
        queued_messages: false,
        ready_at: false,
    };
    let present = AgentRuntimeEffects { cleanup_debt: true, ..empty };
    let fresh = no_agent_runtime_effects(&lifecycle, empty);
    let involved = no_agent_runtime_effects(&lifecycle, present);
    let manual = no_agent_runtime_effects(&AgentOrigin::Manual, empty);
    assert(fresh && !involved && !manual); // checks agent_runtime_effects_rule with agent_transition_client::check_agent_runtime_effects in store_cases::agent_lifecycle_rollback_requires_all_runtime_effects_absent
}


pub fn check_agent_failure(status: AgentStatus, class: &str, detail: &str) {
    let result = admit_agent_failure(status, class, detail);
    let ghost admitted = status is Starting && has_non_whitespace(class@) && has_non_whitespace(detail@);
    let ghost refusal = SandboxModelError::InvalidValue { field: "agent.failure" };
    let ghost exact = result == if admitted { Ok(AgentStatus::Failed) } else { Err(refusal) };
    assert(exact); // checks agent_failure_rule with agent_transition_client::check_agent_failure in agent_transition::only_a_starting_agent_with_a_stated_reason_fails
}

pub fn check_agent_revision(revision: u64) {
    let result = next_agent_revision(revision);
    let ghost refusal = SandboxModelError::InvalidValue { field: "agent.revision" };
    let ghost exact = result == if revision == u64::MAX { Err(refusal) } else { Ok((revision + 1) as u64) };
    assert(exact); // checks agent_revision_rule with agent_transition_client::check_agent_revision in agent_transition::the_last_revision_cannot_advance
}

} // verus!

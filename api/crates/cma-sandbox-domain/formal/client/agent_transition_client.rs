use cma_sandbox_domain::agent_transition::plan_agent_startup_failure;
use cma_sandbox_domain::typed_failure::TypedFailure;
use cma_sandbox_domain::agent::AgentOrigin;
use cma_sandbox_domain::agent_transition::{no_agent_runtime_effects, AgentRuntimeEffects};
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

pub fn check_agent_startup_failure() {
    proof {
        reveal_strlit("class");
        reveal_strlit("detail");
        reveal_strlit(" ");
        assert(!"class"@[0].is_whitespace());
        assert(!"detail"@[0].is_whitespace());
        assert(forall|i: int| 0 <= i < " "@.len() ==> (#[trigger] " "@[i]).is_whitespace());
    }
    let failure = TypedFailure { class: "class".to_owned(), detail: "detail".to_owned() };
    let blank = TypedFailure { class: "class".to_owned(), detail: " ".to_owned() };
    let next = plan_agent_startup_failure(AgentStatus::Starting, &failure, 6);
    let overflow = plan_agent_startup_failure(AgentStatus::Starting, &failure, u64::MAX);
    let refused = plan_agent_startup_failure(AgentStatus::Starting, &blank, u64::MAX);
    let ghost accurate = next == Ok((AgentStatus::Failed, Some(7)))
        && overflow == Ok((AgentStatus::Failed, None))
        && refused == Err(SandboxModelError::InvalidValue { field: "agent.failure" });
    assert(accurate); // checks agent_startup_failure_rule with agent_transition_client::check_agent_startup_failure in store_cases::agent_startup_failure_keeps_refusal_and_mutation_order
}

} // verus!

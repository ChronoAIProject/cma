use crate::status::{agent_edge, agent_label, transition_refusal};

verus! {

pub open spec fn agent_transition_plan_rule(
    state: AgentTransitionState<'_>,
    next: AgentStatus,
    reason: Option<&AgentStopReason>,
    result: Result<(AgentStatus, u64, AgentTransitionStamp), SandboxModelError>,
) -> bool {
    let valid_intent = if next is Stopped {
        reason is Some && (state.requested_stop_reason is None
            || *state.requested_stop_reason->0 == *reason->0)
    } else {
        reason is None
    };
    if !valid_intent {
        result == Err(SandboxModelError::InvalidValue { field: "agent.stop_reason" })
    } else if !agent_edge(state.status, next) {
        result is Err && transition_refusal(
            result->Err_0, "agent", agent_label(state.status), agent_label(next),
        )
    } else if next is Ready && (state.conversation_id is None || state.runtime_generation is None) {
        result == Err(SandboxModelError::InvalidValue { field: "agent.conversation_id" })
    } else if state.revision == u64::MAX {
        result == Err(SandboxModelError::InvalidValue { field: "agent.revision" })
    } else {
        let stamp = if next is Ready && state.ready_at is None {
            AgentTransitionStamp::FirstReady
        } else if next is Stopped {
            AgentTransitionStamp::Stopped
        } else if next is Deleted {
            AgentTransitionStamp::Deleted
        } else {
            AgentTransitionStamp::Keep
        };
        result is Ok && result->Ok_0.0 == next
            && result->Ok_0.1 as int == state.revision as int + 1
            && result->Ok_0.2 == stamp
    }
}

pub open spec fn agent_runtime_effects_rule(
    origin: &AgentOrigin, effects: AgentRuntimeEffects, result: bool,
) -> bool {
    !result <==> !(origin is Lifecycle)
        || effects.work_receipts
        || effects.cleanup_debt
        || effects.resolved_skills
        || effects.warm_conversation_id
        || effects.live_skills
        || effects.conversation_id
        || effects.runtime_generation
        || effects.active_turn
        || effects.operation
        || effects.queued_messages
        || effects.ready_at
}

pub open spec fn agent_startup_failure_rule(
    status: AgentStatus, failure: &TypedFailure, revision: u64,
    result: Result<(AgentStatus, Option<u64>), SandboxModelError>,
) -> bool {
    if status is Starting
        && cma_types::resource_access::has_non_whitespace(failure.class@)
        && cma_types::resource_access::has_non_whitespace(failure.detail@)
    {
        &&& result is Ok && result->Ok_0.0 is Failed
        &&& if revision == u64::MAX {
            result->Ok_0.1 is None
        } else {
            result->Ok_0.1 is Some && result->Ok_0.1->Some_0 as int == revision as int + 1
        }
    } else {
        result == Err(SandboxModelError::InvalidValue { field: "agent.failure" })
    }
}

} // verus!

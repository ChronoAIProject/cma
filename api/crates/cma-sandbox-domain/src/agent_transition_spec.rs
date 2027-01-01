use cma_types::resource_access::has_non_whitespace;

verus! {

pub open spec fn agent_runtime_effects_rule(
    lifecycle_origin: bool, effects: AgentRuntimeEffects, result: bool,
) -> bool {
    !result <==> !lifecycle_origin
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

pub open spec fn agent_failure_rule(
    status: AgentStatus, class: &str, detail: &str, result: Result<AgentStatus, SandboxModelError>,
) -> bool {
    if status is Starting && has_non_whitespace(class@) && has_non_whitespace(detail@) {
        result == Ok::<AgentStatus, SandboxModelError>(AgentStatus::Failed)
    } else {
        result == Err::<AgentStatus, SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.failure" })
    }
}

pub open spec fn agent_revision_rule(revision: u64, result: Result<u64, SandboxModelError>) -> bool {
    match result {
        Ok(next) => next as int == revision as int + 1,
        Err(error) => revision == u64::MAX
            && error == SandboxModelError::InvalidValue { field: "agent.revision" },
    }
}

} // verus!

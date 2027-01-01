use crate::rules::{
    agent_tool_initial_candidate_result, agent_tool_lineage_current_result,
    agent_tool_runtime_current_result,
};

verus! {

pub open spec fn tool_scope_admission_rule(
    managed: bool, lineage: AgentToolLineage<'_>, stored_runtime: &str, requested_runtime: &str,
    generation: Option<u64>, allowed: bool,
) -> bool {
    allowed <==> managed && agent_tool_lineage_current_result(lineage, true)
        && agent_tool_runtime_current_result(stored_runtime, requested_runtime, generation, true)
}

#[verifier::prophetic]
pub open spec fn tool_initial_enrollment_rule<F: FnOnce() -> Option<u64>>(
    status: AgentStatus, ready_at: Option<&str>, conversation: Option<&str>, read_fence: F,
    allowed: bool,
) -> bool {
    if agent_tool_initial_candidate_result(status, ready_at, conversation, true) {
        exists |fence: Option<u64>| #[trigger] read_fence.ensures((), fence)
            && allowed == fence.is_some()
    } else {
        !allowed
    }
}

pub open spec fn tool_enrollment_candidate(
    status: AgentStatus, ready_at: Option<&str>, conversation: Option<&str>,
) -> bool {
    agent_tool_initial_candidate_result(status, ready_at, conversation, true)
}

/// Only an initial Agent reads a fence. That read supplies one complete optional fence.
#[verifier::prophetic]
pub open spec fn tool_enrollment_answers_once<F: FnOnce() -> Option<u64>>(
    status: AgentStatus, ready_at: Option<&str>, conversation: Option<&str>, read_fence: F,
) -> bool {
    tool_enrollment_candidate(status, ready_at, conversation) ==> (
        read_fence.requires(())
        && forall |one: Option<u64>, other: Option<u64>|
            #[trigger] read_fence.ensures((), one) && #[trigger] read_fence.ensures((), other)
                ==> one == other
    )
}

}

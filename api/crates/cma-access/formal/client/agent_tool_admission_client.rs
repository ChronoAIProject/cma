use cma_access::agent_tool_admission::{
    tool_enrollment_answers_once, tool_initial_enrollment, tool_initial_enrollment_rule,
    tool_scope_admitted,
};
use cma_access::agent_tool_authority::AgentToolLineage;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_tool_scope_admission(lineage: AgentToolLineage<'_>) {
    let foreign = tool_scope_admitted(true, lineage, "local", "foreign", Some(17));
    proof { reveal_strlit("local"); reveal_strlit("foreign"); }
    assert(!foreign); // checks tool_scope_admission_rule with agent_tool_admission_client::check_tool_scope_admission in agent_tool_admission::tool_scope_requires_the_exact_runtime
}

pub fn check_tool_initial_enrollment() {
    let read_fence = || -> (out: Option<u64>) requires false { Some(9) };
    let already_ready = tool_initial_enrollment(AgentStatus::Starting, Some("ready"), None, read_fence);
    let read_fence = || -> (out: Option<u64>) ensures out == Some(9u64) { Some(9) };
    let candidate = tool_initial_enrollment(AgentStatus::Starting, None, None, read_fence);
    let read_fence = || -> (out: Option<u64>) ensures out.is_none() { None };
    let no_lease = tool_initial_enrollment(AgentStatus::Starting, None, None, read_fence);
    assert(!already_ready); // checks tool_initial_enrollment_rule with agent_tool_admission_client::check_tool_initial_enrollment in agent_tool_admission::tool_enrollment_reads_the_fence_only_for_an_initial_agent
    assert(candidate);
    assert(!no_lease);
}

proof fn enrollment_has_one_answer<F: FnOnce() -> Option<u64>>(
    status: AgentStatus, ready_at: Option<&str>, conversation: Option<&str>, read_fence: F,
    one: bool, other: bool,
)
    requires
        tool_enrollment_answers_once(status, ready_at, conversation, read_fence),
        tool_initial_enrollment_rule(status, ready_at, conversation, read_fence, one),
        tool_initial_enrollment_rule(status, ready_at, conversation, read_fence, other),
    ensures one == other,
{
}

pub fn ambiguous_fence_is_refused_only_if_read() {
    let read_fence = || -> (out: Option<u64>) ensures true { Some(9) };
    assert(read_fence.ensures((), Some(9u64)) && read_fence.ensures((), None));
    assert(!tool_enrollment_answers_once(AgentStatus::Starting, None, None, read_fence));
    assert(tool_enrollment_answers_once(AgentStatus::Starting, Some("ready"), None, read_fence));
}

}

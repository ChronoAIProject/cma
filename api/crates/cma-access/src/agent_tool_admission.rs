//! Joined authority for Agent tool attachment and initial enrollment.

use cma_sandbox_domain::status::AgentStatus;

use crate::rules::{
    agent_tool_enrollment_fence, agent_tool_initial_candidate, agent_tool_lineage_current,
    agent_tool_runtime_current, AgentToolLineage,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_tool_admission_spec.rs");

/// Attachment needs managed custody, current lineage, and the exact current runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures tool_scope_admission_rule(managed, lineage, stored_runtime, requested_runtime, generation, allowed)))]
pub fn tool_scope_admitted(
    managed: bool,
    lineage: AgentToolLineage<'_>,
    stored_runtime: &str,
    requested_runtime: &str,
    generation: Option<u64>,
) -> bool {
    managed
        && agent_tool_lineage_current(lineage)
        && agent_tool_runtime_current(stored_runtime, requested_runtime, generation)
}

/// Read the start fence only for an Agent that has yet to become ready or publish.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires agent_tool_initial_candidate_result(status, ready_at, conversation, true) ==> read_fence.requires(()),
    ensures tool_initial_enrollment_rule(status, ready_at, conversation, read_fence, allowed)
))]
pub fn tool_initial_enrollment(
    status: AgentStatus,
    ready_at: Option<&str>,
    conversation: Option<&str>,
    read_fence: impl FnOnce() -> Option<u64>,
) -> bool {
    agent_tool_initial_candidate(status, ready_at, conversation)
        && agent_tool_enrollment_fence(read_fence())
}

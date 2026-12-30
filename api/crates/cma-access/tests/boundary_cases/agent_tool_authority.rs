use cma_access::agent_tool_authority::{
    agent_tool_enrollment_fence, agent_tool_initial_candidate, agent_tool_runtime_current,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn initial_tool_enrollment_requires_unpublished_start_fence() {
    assert!(agent_tool_initial_candidate(
        AgentStatus::Starting,
        None,
        None
    ));
    assert!(!agent_tool_initial_candidate(
        AgentStatus::Ready,
        None,
        None
    ));
    assert!(!agent_tool_initial_candidate(
        AgentStatus::Restarting,
        None,
        None
    ));
    assert!(!agent_tool_initial_candidate(
        AgentStatus::Starting,
        Some("now"),
        None,
    ));
    assert!(!agent_tool_initial_candidate(
        AgentStatus::Starting,
        None,
        Some("retained"),
    ));
    assert!(agent_tool_enrollment_fence(Some(2)));
    assert!(!agent_tool_enrollment_fence(None));
}

#[test]
fn tool_attachment_requires_that_runtime_and_a_nonzero_generation() {
    assert!(agent_tool_runtime_current("runtime", "runtime", Some(1)));
    assert!(!agent_tool_runtime_current("runtime", "other", Some(1)));
    assert!(!agent_tool_runtime_current("runtime", "runtime", Some(0)));
    assert!(!agent_tool_runtime_current("runtime", "runtime", None));
}

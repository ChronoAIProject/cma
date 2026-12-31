use cma_core_store::agent_tool_open_identity::{
    tool_open_conversation, tool_open_generation, tool_open_initial,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

#[test]
fn only_initial_open_without_restart_is_eligible() {
    assert!(tool_open_initial(Some(1), AgentStatus::Ready, None));
    assert!(tool_open_initial(
        Some(1),
        AgentStatus::Starting,
        Some(MajorOpKind::StartAgent)
    ));
    assert!(!tool_open_initial(None, AgentStatus::Ready, None));
    assert!(!tool_open_initial(Some(2), AgentStatus::Ready, None));
    assert!(!tool_open_initial(Some(1), AgentStatus::Restarting, None));
    assert!(!tool_open_initial(
        Some(1),
        AgentStatus::Ready,
        Some(MajorOpKind::RestartAgent)
    ));
}

#[test]
fn requested_resume_binds_exact_conversation() {
    assert!(tool_open_conversation(None, None));
    assert!(tool_open_conversation(None, Some("b")));
    assert!(tool_open_conversation(Some("a"), Some("a")));
    assert!(!tool_open_conversation(Some("a"), None));
    assert!(!tool_open_conversation(Some("a"), Some("b")));
}

#[test]
fn published_runtime_requires_both_equal_generations() {
    assert!(tool_open_generation(Some(0), Some(0)));
    assert!(tool_open_generation(Some(5), Some(5)));
    assert!(!tool_open_generation(Some(4), Some(5)));
    assert!(!tool_open_generation(None, Some(5)));
    assert!(!tool_open_generation(Some(5), None));
    assert!(!tool_open_generation(None, None));
}

use cma_access::agent_tool_authority::{
    agent_tool_conversation_id, agent_tool_enrollment_fence, agent_tool_initial_candidate,
    agent_tool_lineage_current, agent_tool_runtime_current, agent_tool_worktree_access,
    AgentToolLineage, AgentToolWorktree,
};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use cma_types::AgentId;

#[test]
fn tool_conversation_ids_use_the_exact_utf8_and_whitespace_limits() {
    assert!(agent_tool_conversation_id("a"));
    assert!(agent_tool_conversation_id("part\u{2003}second"));
    let maximum = "é".repeat(256);
    assert!(agent_tool_conversation_id(&maximum));
    assert!(!agent_tool_conversation_id(&(maximum + "a")));
    for invalid in [
        "",
        " leading",
        "trailing\u{2003}",
        "before\0after",
        "before\u{85}after",
    ] {
        assert!(!agent_tool_conversation_id(invalid));
    }
}

#[test]
fn tool_lineage_requires_current_parents_and_attachment() {
    assert_eq!(
        agent_tool_worktree_access(WorktreeStatus::Creating),
        AgentToolWorktree::NeedsLiveStartFence
    );
    assert_eq!(
        agent_tool_worktree_access(WorktreeStatus::Ready),
        AgentToolWorktree::Ready
    );
    assert_eq!(
        agent_tool_worktree_access(WorktreeStatus::Removing),
        AgentToolWorktree::Unavailable
    );
    let agent = AgentId("agent".into());
    let other = AgentId("other".into());
    let lineage = || AgentToolLineage {
        agent: &agent,
        attached_agent: Some(&agent),
        agent_status: AgentStatus::Restarting,
        stopped_at: None,
        deleted_at: None,
        stop_requested: false,
        sandbox_status: SandboxStatus::Active,
        workspace_status: WorkspaceStatus::Ready,
        worktree: AgentToolWorktree::Ready,
        live_start_fence: None,
    };
    assert!(agent_tool_lineage_current(lineage()));
    let mut refused = lineage();
    refused.attached_agent = Some(&other);
    assert!(!agent_tool_lineage_current(refused));
    let mut refused = lineage();
    refused.sandbox_status = SandboxStatus::Paused;
    assert!(!agent_tool_lineage_current(refused));
    let mut refused = lineage();
    refused.workspace_status = WorkspaceStatus::Preparing;
    assert!(!agent_tool_lineage_current(refused));
    let mut refused = lineage();
    refused.deleted_at = Some("retained");
    assert!(!agent_tool_lineage_current(refused));
    let mut refused = lineage();
    refused.stop_requested = true;
    assert!(!agent_tool_lineage_current(refused));
    let mut creating = lineage();
    creating.worktree = AgentToolWorktree::NeedsLiveStartFence;
    assert!(!agent_tool_lineage_current(creating));
    let mut creating = lineage();
    creating.worktree = AgentToolWorktree::NeedsLiveStartFence;
    creating.live_start_fence = Some(2);
    assert!(agent_tool_lineage_current(creating));
}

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

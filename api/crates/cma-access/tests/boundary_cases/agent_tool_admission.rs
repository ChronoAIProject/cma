use cma_access::agent_tool_admission::{tool_initial_enrollment, tool_scope_admitted};
use cma_access::agent_tool_authority::{AgentToolLineage, AgentToolWorktree};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use cma_types::AgentId;

#[test]
fn tool_scope_requires_the_exact_runtime() {
    let agent = AgentId("agent".into());
    let lineage = || AgentToolLineage {
        agent: &agent,
        attached_agent: Some(&agent),
        agent_status: AgentStatus::Ready,
        stopped_at: None,
        deleted_at: None,
        stop_requested: false,
        sandbox_status: SandboxStatus::Active,
        workspace_status: WorkspaceStatus::Ready,
        worktree: AgentToolWorktree::Ready,
        live_start_fence: None,
    };
    assert!(tool_scope_admitted(
        true,
        lineage(),
        "local",
        "local",
        Some(17)
    ));
    assert!(!tool_scope_admitted(
        true,
        lineage(),
        "local",
        "foreign",
        Some(17)
    ));
    assert!(!tool_scope_admitted(
        true,
        lineage(),
        "local",
        "local",
        Some(0)
    ));
    assert!(!tool_scope_admitted(
        false,
        lineage(),
        "local",
        "local",
        Some(17)
    ));
}

#[test]
fn tool_enrollment_reads_the_fence_only_for_an_initial_agent() {
    let mut reads = 0;
    assert!(tool_initial_enrollment(
        AgentStatus::Starting,
        None,
        None,
        || {
            reads += 1;
            Some(9)
        }
    ));
    assert_eq!(reads, 1);
    assert!(!tool_initial_enrollment(
        AgentStatus::Starting,
        None,
        None,
        || None
    ));
    assert!(!tool_initial_enrollment(
        AgentStatus::Starting,
        Some("ready"),
        None,
        || { panic!("ready Agent must not read the start fence") }
    ));
    assert!(!tool_initial_enrollment(
        AgentStatus::Starting,
        None,
        Some("native"),
        || { panic!("published Agent must not read the start fence") }
    ));
}

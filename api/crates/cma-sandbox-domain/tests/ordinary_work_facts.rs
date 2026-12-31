use cma_sandbox_domain::agent_work::{AgentWorkLease, AgentWorkState};
use cma_sandbox_domain::workspace_work::{WorkspaceWorkLease, WorkspaceWorkState};

#[test]
fn ordinary_work_uses_exact_owner_and_last_fence() {
    let mut agent = AgentWorkState::settled("ready".into());
    let mut workspace = WorkspaceWorkState::new("ready".into());
    assert!(!agent.owns("owner", 7));
    assert!(!workspace.owns("owner", 7));
    agent.lease = Some(AgentWorkLease {
        holder: "owner".into(),
        fence: 7,
        expires_at: "until".into(),
    });
    workspace.lease = Some(WorkspaceWorkLease {
        holder: "owner".into(),
        fence: 7,
        expires_at: "until".into(),
    });
    for (holder, fence, expected) in [("owner", 7, true), ("other", 7, false), ("owner", 8, false)]
    {
        assert_eq!(agent.owns(holder, fence), expected);
        assert_eq!(workspace.owns(holder, fence), expected);
    }
    for (next, expected) in [
        (0, None),
        (1, None),
        (2, Some(1)),
        (u64::MAX, Some(u64::MAX - 1)),
    ] {
        workspace.next_fence = next;
        assert_eq!(workspace.last_fence(), expected);
    }
}

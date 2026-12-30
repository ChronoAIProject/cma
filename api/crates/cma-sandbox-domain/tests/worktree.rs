use cma_sandbox_domain::status::WorktreeStatus;
use cma_sandbox_domain::worktree::Worktree;
use cma_sandbox_domain::SandboxModelError;
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

fn retained() -> Worktree {
    Worktree {
        id: WorktreeId("wkt_fixture".into()),
        workspace_id: WorkspaceId("wks_fixture".into()),
        sandbox_id: SandboxId("sbx_fixture".into()),
        owner: SubjectId("owner".into()),
        name: "wt-3".into(),
        path: "/home/cma/workspace/.worktrees/wt-3".into(),
        branch: "cma/wt-3".into(),
        base_commit: "recorded".into(),
        status: WorktreeStatus::Creating,
        agent_id: Some(AgentId("agt_fixture".into())),
        revision: 38,
    }
}

#[test]
fn worktree_removal_checks_status_then_advances_one_revision() {
    let mut tree = retained();
    let expected = Worktree {
        status: WorktreeStatus::Removing,
        revision: 39,
        ..tree.clone()
    };
    tree.remove_abandoned_agent_worktree().unwrap();
    assert_eq!(tree, expected);

    let mut orphan = Worktree {
        agent_id: None,
        revision: u64::MAX,
        ..retained()
    };
    let before = orphan.clone();
    assert_eq!(
        orphan.remove_abandoned_agent_worktree(),
        Err(SandboxModelError::InvalidValue { field: "worktree" })
    );
    assert_eq!(orphan, before);
    orphan.agent_id = Some(AgentId("agt_fixture".into()));
    let before = orphan.clone();
    assert_eq!(
        orphan.remove_abandoned_agent_worktree(),
        Err(SandboxModelError::InvalidValue {
            field: "worktree.revision"
        })
    );
    assert_eq!(orphan, before);

    assert!(matches!(
        orphan.transition(WorktreeStatus::Removed),
        Err(SandboxModelError::InvalidTransition {
            resource: "worktree",
            ..
        })
    ));
    assert_eq!(orphan, before);
}

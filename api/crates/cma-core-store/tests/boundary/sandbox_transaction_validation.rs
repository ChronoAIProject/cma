use cma_core_store::sandbox_transaction_validation::rules::{
    initial_worktree_agent_matches, workspace_event_matches, FailureFields, InitialAgent,
    InitialWorktree, WorkspaceEvent, WorkspaceFields,
};

#[test]
fn initial_lineage_rejects_a_foreign_owner() {
    let worktree = InitialWorktree {
        revision: 1,
        id: "worktree-a",
        workspace: "workspace-a",
        sandbox: "sandbox-a",
        owner: "owner-a",
        attached_agent: Some("agent-a"),
    };
    let mut agent = InitialAgent {
        revision: 1,
        last_seq: 0,
        id: "agent-a",
        worktree: "worktree-a",
        workspace: "workspace-a",
        sandbox: "sandbox-a",
        owner: "owner-a",
    };
    assert!(initial_worktree_agent_matches(&worktree, &agent));
    agent.owner = "owner-b";
    assert!(!initial_worktree_agent_matches(&worktree, &agent));
    agent.owner = "owner-a";
    agent.last_seq = 1;
    assert!(!initial_worktree_agent_matches(&worktree, &agent));
    agent.last_seq = 0;
    let unlinked = InitialWorktree {
        attached_agent: None,
        ..worktree
    };
    assert!(!initial_worktree_agent_matches(&unlinked, &agent));
}

#[test]
fn terminal_events_require_the_exact_commit_and_failure() {
    let workspace = WorkspaceFields {
        id: "workspace-a",
        status: "ready",
        commit: Some("recorded revision"),
        failure: None,
    };
    assert!(workspace_event_matches(
        &workspace,
        &WorkspaceEvent::Ready {
            id: "workspace-a",
            commit: "recorded revision",
        },
    ));
    assert!(!workspace_event_matches(
        &workspace,
        &WorkspaceEvent::Ready {
            id: "workspace-a",
            commit: "different revision",
        },
    ));
    assert!(!workspace_event_matches(&workspace, &WorkspaceEvent::Other));

    let failed = WorkspaceFields {
        id: "workspace-a",
        status: "failed",
        commit: None,
        failure: Some(FailureFields {
            class: "startup",
            detail: "bound workspace absent",
        }),
    };
    assert!(workspace_event_matches(
        &failed,
        &WorkspaceEvent::Failed {
            id: "workspace-a",
            failure: FailureFields {
                class: "startup",
                detail: "bound workspace absent",
            },
        },
    ));
    assert!(!workspace_event_matches(
        &failed,
        &WorkspaceEvent::Failed {
            id: "workspace-a",
            failure: FailureFields {
                class: "startup",
                detail: "different failure",
            },
        },
    ));
    let removed = WorkspaceFields {
        status: "removed",
        ..workspace
    };
    assert!(workspace_event_matches(
        &removed,
        &WorkspaceEvent::Removed { id: "workspace-a" },
    ));
    assert!(!workspace_event_matches(
        &removed,
        &WorkspaceEvent::Removed { id: "workspace-b" },
    ));
}

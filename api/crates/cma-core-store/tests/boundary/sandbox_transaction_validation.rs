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

#[test]
fn ready_transition_requires_the_prepared_workspace_parent() {
    use cma_core_store::sandbox_transaction_validation::rules::{
        workspace_ready_transition, ReadyWorkspace, ReadyWrite,
    };
    use cma_sandbox_domain::status::WorkspaceStatus;

    let prepared = ReadyWorkspace {
        status: WorkspaceStatus::Preparing,
        owner: "owner-a",
        sandbox_id: "sbx-a",
    };
    let ready = ReadyWorkspace {
        status: WorkspaceStatus::Ready,
        ..prepared
    };
    assert_eq!(
        workspace_ready_transition(&prepared, &ready),
        ReadyWrite::ReadParent {
            sandbox_id: "sbx-a"
        },
    );
    assert_eq!(
        workspace_ready_transition(&ready, &prepared),
        ReadyWrite::Skip
    );
    assert_eq!(
        workspace_ready_transition(&ready, &ready),
        ReadyWrite::Refuse
    );
    for changed in [
        ReadyWorkspace {
            owner: "owner-b",
            ..ready
        },
        ReadyWorkspace {
            sandbox_id: "sbx-b",
            ..ready
        },
    ] {
        assert_eq!(
            workspace_ready_transition(&prepared, &changed),
            ReadyWrite::Refuse
        );
    }
}

#[test]
fn ready_parent_requires_the_owner_before_checking_bootstrap() {
    use cma_core_store::sandbox_transaction_validation::rules::{
        workspace_ready_parent, ReadyParent,
    };
    use cma_sandbox_domain::status::SandboxStatus;

    assert_eq!(
        workspace_ready_parent("a", "b", SandboxStatus::Active),
        ReadyParent::Refuse
    );
    assert_eq!(
        workspace_ready_parent("a", "b", SandboxStatus::Provisioning),
        ReadyParent::Refuse
    );
    assert_eq!(
        workspace_ready_parent("a", "a", SandboxStatus::Active),
        ReadyParent::Active
    );
    assert_eq!(
        workspace_ready_parent("a", "a", SandboxStatus::Provisioning),
        ReadyParent::CheckBootstrap
    );
}

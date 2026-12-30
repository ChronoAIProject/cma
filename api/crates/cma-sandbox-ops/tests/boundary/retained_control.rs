use cma_sandbox_ops::{agent_process_proof::stop_matches_runtime, retained_control_rules::*};
use layer2_core::{
    sandbox::store::{AgentRuntimeLineage, AgentStopReceipt},
    AgentId, WorkspaceId,
};

#[path = "../../src/worker/lifecycle/reopen_agent_fixture.rs"]
mod test_agent;

#[test]
fn parent_projection_preserves_stop_and_restart_admission() {
    use cma_sandbox_ops::agent_process_proof::parents_permit_close_proof;
    use layer2_core::{
        profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot},
        sandbox::{
            Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
            Worktree, WorktreeStatus,
        },
        SubjectId, WorkspaceProfileId,
    };

    let (sandbox, _) = super::runtime_authority_fixture();
    let mut agent = test_agent::agent_fixture();
    agent.sandbox_id = sandbox.id.clone();
    let mut workspace = Workspace {
        id: agent.workspace_id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: agent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("profile".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                name: "workspace".into(),
                location: WorkspaceLocation::Directory {
                    name: "workspace".into(),
                },
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "workspace".into(),
        path: "/home/cma/workspace".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(agent.updated_at.clone()),
        next_worktree_number: 2,
        created_at: agent.created_at.clone(),
        ready_at: Some(agent.updated_at.clone()),
        failed: None,
        removed_at: None,
        revision: 1,
    };
    let mut worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: agent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/workspace/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };

    assert!(parents_permit_close_proof(
        &agent, &sandbox, &workspace, &worktree, false
    ));
    workspace.status = WorkspaceStatus::Removing;
    assert!(parents_permit_close_proof(
        &agent, &sandbox, &workspace, &worktree, true
    ));
    assert!(!parents_permit_close_proof(
        &agent, &sandbox, &workspace, &worktree, false
    ));
    worktree.owner = SubjectId("replacement".into());
    assert!(!parents_permit_close_proof(
        &agent, &sandbox, &workspace, &worktree, true
    ));
}

#[test]
fn close_parent_authority_rule() {
    let facts = || CloseParents {
        agent_sandbox: "sandbox",
        agent_owner: "owner",
        agent_workspace: "workspace",
        sandbox: "sandbox",
        sandbox_owner: "owner",
        sandbox_active: true,
        operation_pending: false,
        runtime_present: true,
        workspace: "workspace",
        workspace_sandbox: "sandbox",
        workspace_owner: "owner",
        workspace_ready: true,
        workspace_removing: false,
        settle_stop: false,
    };
    assert!(close_parent_authority(facts()));
    assert!(close_parent_authority(CloseParents {
        workspace_ready: false,
        workspace_removing: true,
        settle_stop: true,
        ..facts()
    }));
    for refused in [
        CloseParents {
            workspace_ready: false,
            workspace_removing: true,
            ..facts()
        },
        CloseParents {
            operation_pending: true,
            ..facts()
        },
        CloseParents {
            sandbox_active: false,
            ..facts()
        },
        CloseParents {
            runtime_present: false,
            ..facts()
        },
        CloseParents {
            agent_sandbox: "other",
            ..facts()
        },
        CloseParents {
            sandbox_owner: "other",
            ..facts()
        },
        CloseParents {
            workspace: "other",
            ..facts()
        },
        CloseParents {
            workspace_sandbox: "other",
            ..facts()
        },
        CloseParents {
            workspace_owner: "other",
            ..facts()
        },
    ] {
        assert!(!close_parent_authority(refused));
    }
}

#[test]
fn stop_runtime_binding_rule() {
    assert!(stop_runtime_binding(
        "sandbox",
        "sandbox",
        Some(7),
        7,
        Some("boot"),
        "boot"
    ));
    assert!(!stop_runtime_binding(
        "sandbox",
        "sandbox",
        Some(7),
        7,
        None,
        "boot"
    ));
    assert!(!stop_runtime_binding(
        "sandbox",
        "sandbox",
        Some(8),
        7,
        Some("boot"),
        "boot"
    ));
    assert!(!stop_runtime_binding(
        "other",
        "sandbox",
        Some(7),
        7,
        Some("boot"),
        "boot"
    ));
}

#[test]
fn stop_home_identity_rule() {
    assert!(stop_home_identity(Some("home"), "home"));
    assert!(!stop_home_identity(None, "home"));
    assert!(!stop_home_identity(Some("other"), "home"));
}

#[test]
fn stop_receipt_matches_current_home_and_boot() {
    let (mut sandbox, status) = super::runtime_authority_fixture();
    let mut stop = AgentStopReceipt {
        agent_id: AgentId("agent".into()),
        workspace_id: WorkspaceId("workspace".into()),
        runtime: AgentRuntimeLineage {
            sandbox_id: sandbox.id.clone(),
            generation: status.generation,
            boot_id: status.boot_id,
            home_identity: status.home_identity,
        },
        operation_id: "stop".into(),
        originating_fence: 1,
        completed_at: "2026-09-05T00:00:00Z".into(),
    };
    assert!(stop_matches_runtime(&stop, &sandbox));
    stop.runtime.boot_id = "b".repeat(32);
    assert!(!stop_matches_runtime(&stop, &sandbox));
    stop.runtime.boot_id = "a".repeat(32);
    sandbox.lifecycle.home = None;
    assert!(!stop_matches_runtime(&stop, &sandbox));
}

#[test]
fn missing_restart_stop_rule() {
    use MissingRestartStop::*;
    assert_eq!(missing_restart_stop(true, true), TurnUnsettled);
    assert_eq!(missing_restart_stop(true, false), TurnUnsettled);
    assert_eq!(missing_restart_stop(false, true), TurnUnsettled);
    assert_eq!(missing_restart_stop(false, false), ControlConflict);
}

#[test]
fn retained_grant_owner_rule() {
    assert!(retained_grant_owner("owner", 4, "owner", 4));
    assert!(!retained_grant_owner("owner", 5, "owner", 4));
    assert!(!retained_grant_owner("other", 4, "owner", 4));
}

#[test]
fn retained_grant_capacity_rule() {
    assert!(retained_grant_capacity(1000, 2048, 1000, 2048, true));
    assert!(!retained_grant_capacity(1000, 2048, 1000, 4096, true));
    assert!(!retained_grant_capacity(1000, 2048, 2000, 2048, true));
    assert!(!retained_grant_capacity(1000, 2048, 1000, 2048, false));
}

#[test]
fn retained_predecessor_allowed_rule() {
    assert!(retained_predecessor_allowed(true, true));
    assert!(!retained_predecessor_allowed(true, false));
    assert!(!retained_predecessor_allowed(false, true));
}

#[test]
fn retained_grant_proposal_rule() {
    let proposal = || RetainedProposal {
        sandbox: "sandbox",
        owner: "owner",
        sandbox_revision: 4,
        policy_revision: 3,
        journal_recovery: false,
    };
    assert!(retained_grant_proposal(proposal(), proposal()));
    for refused in [
        RetainedProposal {
            sandbox: "other",
            ..proposal()
        },
        RetainedProposal {
            owner: "other",
            ..proposal()
        },
        RetainedProposal {
            sandbox_revision: 5,
            ..proposal()
        },
        RetainedProposal {
            policy_revision: 4,
            ..proposal()
        },
        RetainedProposal {
            journal_recovery: true,
            ..proposal()
        },
    ] {
        assert!(!retained_grant_proposal(proposal(), refused));
    }
}

#[test]
fn retained_policy_open_rule() {
    assert!(retained_policy_open(false, false));
    assert!(retained_policy_open(true, true));
    assert!(!retained_policy_open(true, false));
}

#[test]
fn retained_redemption_refusal_rule() {
    assert_eq!(
        retained_redemption_refusal(true, Some("closed"), "conflict"),
        "closed"
    );
    assert_eq!(
        retained_redemption_refusal(true, None, "conflict"),
        "conflict"
    );
    assert_eq!(
        retained_redemption_refusal(false, Some("closed"), "unavailable"),
        "unavailable"
    );
}

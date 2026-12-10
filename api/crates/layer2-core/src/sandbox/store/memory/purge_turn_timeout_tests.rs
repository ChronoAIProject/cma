use crate::ids::{AgentCommandId, AgentId, SandboxId, WorkspaceId, WorktreeId};
use crate::profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot};
use crate::sandbox::lifecycle_test_support::{agent as base_agent, sandbox as base_sandbox, NOW};
use crate::sandbox::store::{
    AgentLogStore, AgentStore, SandboxEventStore, SandboxStore, SandboxStoreError,
    SandboxWorkerStore, WorkspaceStore, WorktreeStore,
};
use crate::sandbox::turn_timeout::approval::{
    ApprovalClockBounds, ApprovalLimits, ApprovalOperationBinding, PendingApprovalReceipt,
};
use crate::sandbox::turn_timeout::{TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause};
use crate::sandbox::{
    Agent, AgentLogKind, AgentStatus, AgentStopReason, Sandbox, SandboxEventKind, SandboxStatus,
    SandboxWorkState, SandboxWorkStep, Workspace, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus, WorkspaceWorkState, WorkspaceWorkStep, Worktree, WorktreeStatus,
};
use crate::WorkspaceProfileId;

use super::InMemorySandboxStore;

const ACTION_ID: &str = "712993f5-ce84-4605-91f9-1f61a9b644ab";

fn retired_sandbox(id: &str) -> Sandbox {
    let mut sandbox = base_sandbox();
    sandbox.id = SandboxId(id.into());
    sandbox.name = id.into();
    sandbox.status = SandboxStatus::Retired;
    sandbox.runtime = None;
    sandbox.credential.delivered = false;
    sandbox.credential.current = None;
    sandbox.work = SandboxWorkState::new(SandboxWorkStep::Purge, NOW.into());
    sandbox.retired_at = Some(NOW.into());
    sandbox.purge_after = Some(NOW.into());
    sandbox.revision = 1;
    sandbox
}

fn child_workspace(sandbox: &Sandbox, id: &str) -> Workspace {
    Workspace {
        id: WorkspaceId(id.into()),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_purge".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory { name: id.into() },
                name: id.into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: id.into(),
        path: format!("/home/cma/{id}"),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(WorkspaceWorkStep::None, NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

fn child_worktree(workspace: &Workspace, agent_id: &AgentId, id: &str) -> Worktree {
    Worktree {
        id: WorktreeId(id.into()),
        workspace_id: workspace.id.clone(),
        sandbox_id: workspace.sandbox_id.clone(),
        owner: workspace.owner.clone(),
        name: id.into(),
        path: format!("/home/cma/{id}"),
        branch: format!("cma/{id}"),
        base_commit: "0123456789abcdef".into(),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent_id.clone()),
        revision: 1,
    }
}

fn stopped_agent(sandbox: &Sandbox, workspace: &Workspace, id: &str) -> Agent {
    let mut agent = base_agent(id, &format!("conv-{id}"), 0);
    agent.sandbox_id = sandbox.id.clone();
    agent.workspace_id = workspace.id.clone();
    agent.worktree_id = WorktreeId(format!("wkt_{id}"));
    agent.owner = sandbox.owner.clone();
    agent.status = AgentStatus::Stopped;
    agent.stopped_at = Some(NOW.into());
    agent.stop_reason = Some(AgentStopReason::SandboxRetired);
    agent.revision = 1;
    agent
}

fn binding_for(agent: &Agent) -> TurnTimeoutBinding {
    let conversation_id = agent
        .conversation
        .conversation_id
        .clone()
        .unwrap_or_else(|| "conv-default".into());
    let runtime_generation = agent.conversation.runtime_generation.unwrap_or(1);
    TurnTimeoutBinding {
        agent_id: agent.id.clone(),
        creation_key: agent.creation_key.clone(),
        creation_fingerprint: agent.creation_fingerprint.clone(),
        command_id: AgentCommandId(format!("cmd_{}", agent.id)),
        turn_sequence: 1,
        operation_sequence: 1,
        runtime_generation,
        runtime_boot: "b".repeat(32),
        conversation_id: conversation_id.clone(),
        prompt_id: layer3_adapter::PromptIdentity::new(&conversation_id, runtime_generation, 1)
            .as_str()
            .into(),
    }
}

fn armed_service_timeout(agent: &Agent) -> TurnTimeout {
    TurnTimeout::admit(
        binding_for(agent),
        ACTION_ID.into(),
        TurnTimeoutCause::ServiceDeadline,
        1_000,
        301_000,
    )
    .unwrap()
}

fn dormant_approval_timeout(agent: &Agent) -> TurnTimeout {
    TurnTimeout::admit_approval(
        binding_for(agent),
        ACTION_ID.into(),
        ApprovalLimits::default(),
        ApprovalClockBounds {
            offset_min_ms: 0,
            offset_max_ms: 0,
            valid_until_ms: 901_000,
        },
        1_000,
    )
    .unwrap()
}

fn armed_approval_timeout(agent: &Agent) -> TurnTimeout {
    let op = ApprovalOperationBinding {
        operation_id: "op-approval".into(),
        model_attempt_id: "attempt-1".into(),
        provider: "external".into(),
        authority_digest: "e".repeat(64),
    };
    let registered = dormant_approval_timeout(agent)
        .register_approval_operation(1, op.clone(), 1_000)
        .unwrap();
    let receipt = PendingApprovalReceipt {
        binding: op,
        review_id: "review-1".into(),
        revision: 1,
        created_at_ms: 1_000,
        expires_at_ms: 901_000,
    };
    registered
        .observe_pending_approval(registered.revision(), &receipt, 2_000)
        .unwrap()
}

fn terminal_timeout(agent: &Agent) -> TurnTimeout {
    armed_service_timeout(agent).expire(1, 301_000).unwrap()
}

fn superseded_timeout(agent: &Agent) -> TurnTimeout {
    armed_service_timeout(agent).supersede(1).unwrap()
}

fn tamper(timeout: &TurnTimeout, mutate: impl FnOnce(&mut serde_json::Value)) -> TurnTimeout {
    let mut value = serde_json::to_value(timeout).unwrap();
    mutate(&mut value);
    serde_json::from_value(value).unwrap()
}

async fn seed_hierarchy(
    store: &InMemorySandboxStore,
    sandbox: &Sandbox,
    agents: Vec<Agent>,
) -> (Workspace, Vec<Worktree>, Vec<Agent>) {
    store.create_sandbox(sandbox.clone()).await.unwrap();
    store
        .append_sandbox_event(&sandbox.id, NOW.into(), SandboxEventKind::Created)
        .await
        .unwrap();
    let workspace = child_workspace(sandbox, &format!("wks_{}", sandbox.id));
    store.create_workspace(workspace.clone()).await.unwrap();
    let mut worktrees = Vec::new();
    for mut agent in agents {
        agent.workspace_id = workspace.id.clone();
        let worktree = child_worktree(&workspace, &agent.id, agent.worktree_id.as_str());
        store.create_worktree(worktree.clone()).await.unwrap();
        store.seed_turn_policy_fixture(agent.clone());
        store
            .append_agent_log(
                &agent.id,
                NOW.into(),
                AgentLogKind::Created {
                    workspace_id: workspace.id.clone(),
                    worktree_id: worktree.id.clone(),
                },
            )
            .await
            .unwrap();
        worktrees.push(worktree);
    }
    (
        workspace,
        worktrees,
        store.lock().agents.values().cloned().collect(),
    )
}

#[test]
fn blocks_retired_sandbox_purge_allows_only_absent_or_valid_closed_same_incarnation_timeouts() {
    let sandbox = retired_sandbox("sbx_helper");
    let workspace = child_workspace(&sandbox, "wks_helper");
    let mut agent = stopped_agent(&sandbox, &workspace, "agt_helper");

    assert!(!agent.blocks_retired_sandbox_purge());

    agent.conversation.turn_timeout = Some(terminal_timeout(&agent));
    assert!(!agent.blocks_retired_sandbox_purge());

    agent.conversation.turn_timeout = Some(superseded_timeout(&agent));
    assert!(!agent.blocks_retired_sandbox_purge());

    let approval_armed = armed_approval_timeout(&agent);
    agent.conversation.turn_timeout = Some(
        approval_armed
            .expire(approval_armed.revision(), 301_000)
            .unwrap(),
    );
    assert!(!agent.blocks_retired_sandbox_purge());

    agent.conversation.turn_timeout =
        Some(approval_armed.supersede(approval_armed.revision()).unwrap());
    assert!(!agent.blocks_retired_sandbox_purge());

    for blocking in [
        armed_service_timeout(&agent),
        dormant_approval_timeout(&agent),
        approval_armed,
        tamper(&terminal_timeout(&agent), |v| v["version"] = 2.into()),
        tamper(&terminal_timeout(&agent), |v| {
            v["waiting_since_ms"] = (-1).into()
        }),
        tamper(&terminal_timeout(&agent), |v| {
            v["disposition"]["committed_at_ms"] = 100.into();
        }),
        tamper(&terminal_timeout(&agent), |v| {
            v["binding"]["conversation_id"] = "conv-tampered".into();
        }),
        tamper(&terminal_timeout(&agent), |v| {
            v["binding"]["runtime_generation"] = 99.into();
        }),
        tamper(&terminal_timeout(&agent), |v| {
            v["binding"]["agent_id"] = "agt_other".into();
        }),
        tamper(&terminal_timeout(&agent), |v| {
            v["binding"]["creation_key"] = "other-key".into();
        }),
        tamper(&terminal_timeout(&agent), |v| {
            v["binding"]["creation_fingerprint"] = "f".repeat(64).into();
        }),
        tamper(&superseded_timeout(&agent), |v| {
            v["binding"]["agent_id"] = "agt_other".into();
        }),
        tamper(&superseded_timeout(&agent), |v| {
            v["binding"]["creation_key"] = "other-key".into();
        }),
        tamper(&superseded_timeout(&agent), |v| {
            v["binding"]["creation_fingerprint"] = "f".repeat(64).into();
        }),
    ] {
        agent.conversation.turn_timeout = Some(blocking);
        assert!(agent.blocks_retired_sandbox_purge());
    }
}

#[tokio::test]
async fn memory_purge_succeeds_for_absent_terminal_and_superseded_timeouts_and_removes_hierarchy() {
    let store = InMemorySandboxStore::default();
    let target = retired_sandbox("sbx_purge_ok");
    let ws = child_workspace(&target, "wks_sbx_purge_ok");

    let absent = stopped_agent(&target, &ws, "agt_absent");
    let mut terminal = stopped_agent(&target, &ws, "agt_terminal");
    terminal.conversation.turn_timeout = Some(terminal_timeout(&terminal));
    let mut superseded = stopped_agent(&target, &ws, "agt_superseded");
    superseded.conversation.turn_timeout = Some(superseded_timeout(&superseded));
    let mut approval_superseded = stopped_agent(&target, &ws, "agt_approval_superseded");
    let armed_approval = armed_approval_timeout(&approval_superseded);
    approval_superseded.conversation.turn_timeout =
        Some(armed_approval.supersede(armed_approval.revision()).unwrap());
    let target_agents = vec![absent, terminal, superseded, approval_superseded];
    let (target_ws, target_wts, _) = seed_hierarchy(&store, &target, target_agents.clone()).await;

    // An unrelated Sandbox with an open Armed timeout must not block purging `target`.
    let unrelated = retired_sandbox("sbx_unrelated_armed");
    let unrelated_ws_tpl = child_workspace(&unrelated, "wks_sbx_unrelated_armed");
    let mut unrelated_agent = stopped_agent(&unrelated, &unrelated_ws_tpl, "agt_unrelated_armed");
    unrelated_agent.conversation.turn_timeout = Some(armed_service_timeout(&unrelated_agent));
    let (unrelated_ws, _, _) =
        seed_hierarchy(&store, &unrelated, vec![unrelated_agent.clone()]).await;

    store
        .purge_sandbox(&target.id, target.revision, NOW)
        .await
        .unwrap();

    assert_eq!(store.get_sandbox(&target.id).await.unwrap(), None);
    assert_eq!(store.get_workspace(&target_ws.id).await.unwrap(), None);
    for wt in &target_wts {
        assert_eq!(store.get_worktree(&wt.id).await.unwrap(), None);
    }
    for agent in &target_agents {
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), None);
        assert!(store.agent_log(&agent.id, 0, 10).await.unwrap().is_empty());
    }
    assert!(store
        .sandbox_events(&target.id, 0, 10)
        .await
        .unwrap()
        .is_empty());

    // Unrelated Sandbox and its child records stay intact.
    assert!(store.get_sandbox(&unrelated.id).await.unwrap().is_some());
    assert!(store
        .get_workspace(&unrelated_ws.id)
        .await
        .unwrap()
        .is_some());
    assert!(store
        .get_agent(&unrelated_agent.id)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn memory_purge_refuses_open_malformed_and_mismatched_turn_timeouts_without_mutation() {
    let cases = [
        "armed_service",
        "armed_approval",
        "dormant_approval",
        "malformed_version",
        "malformed_conversation_id",
        "malformed_runtime_generation",
        "terminal_wrong_agent_id",
        "terminal_wrong_creation_key",
        "terminal_wrong_fingerprint",
        "superseded_wrong_agent_id",
        "superseded_other_sandbox_agent",
    ];

    for case in cases {
        let store = InMemorySandboxStore::default();
        let sandbox = retired_sandbox(&format!("sbx_refuse_{case}"));
        let ws_tpl = child_workspace(&sandbox, &format!("wks_sbx_refuse_{case}"));
        let mut agent = stopped_agent(&sandbox, &ws_tpl, &format!("agt_{case}"));

        let other_sandbox = retired_sandbox("sbx_foreign");
        let other_ws = child_workspace(&other_sandbox, "wks_foreign");
        let other_agent = stopped_agent(&other_sandbox, &other_ws, "agt_foreign");

        let timeout = match case {
            "armed_service" => armed_service_timeout(&agent),
            "armed_approval" => armed_approval_timeout(&agent),
            "dormant_approval" => dormant_approval_timeout(&agent),
            "malformed_version" => tamper(&terminal_timeout(&agent), |v| v["version"] = 2.into()),
            "malformed_conversation_id" => tamper(&terminal_timeout(&agent), |v| {
                v["binding"]["conversation_id"] = "conv-mismatch".into();
            }),
            "malformed_runtime_generation" => tamper(&terminal_timeout(&agent), |v| {
                v["binding"]["runtime_generation"] = 99.into();
            }),
            "terminal_wrong_agent_id" => tamper(&terminal_timeout(&agent), |v| {
                v["binding"]["agent_id"] = "agt_other".into();
            }),
            "terminal_wrong_creation_key" => tamper(&terminal_timeout(&agent), |v| {
                v["binding"]["creation_key"] = "other-key".into();
            }),
            "terminal_wrong_fingerprint" => tamper(&terminal_timeout(&agent), |v| {
                v["binding"]["creation_fingerprint"] = "f".repeat(64).into();
            }),
            "superseded_wrong_agent_id" => tamper(&superseded_timeout(&agent), |v| {
                v["binding"]["agent_id"] = "agt_other".into();
            }),
            "superseded_other_sandbox_agent" => superseded_timeout(&other_agent),
            _ => unreachable!(),
        };
        agent.conversation.turn_timeout = Some(timeout);
        let (workspace, worktrees, _) = seed_hierarchy(&store, &sandbox, vec![agent.clone()]).await;

        assert_eq!(
            store
                .purge_sandbox(&sandbox.id, sandbox.revision, NOW)
                .await,
            Err(SandboxStoreError::Conflict),
            "case {case} must refuse purge"
        );
        assert!(
            store.get_sandbox(&sandbox.id).await.unwrap().is_some(),
            "{case}"
        );
        assert!(
            store.get_workspace(&workspace.id).await.unwrap().is_some(),
            "{case}"
        );
        assert!(
            store
                .get_worktree(&worktrees[0].id)
                .await
                .unwrap()
                .is_some(),
            "{case}"
        );
        assert!(
            store.get_agent(&agent.id).await.unwrap().is_some(),
            "{case}"
        );
        assert_eq!(
            store.agent_log(&agent.id, 0, 10).await.unwrap().len(),
            1,
            "{case}"
        );
        assert_eq!(
            store
                .sandbox_events(&sandbox.id, 0, 10)
                .await
                .unwrap()
                .len(),
            1,
            "{case}"
        );
    }
}

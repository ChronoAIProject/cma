use super::*;

use layer2_core::sandbox::store::{
    AgentLogStore, AgentStore, SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult,
    WorkspaceStore, WorktreeStore,
};
use layer2_core::sandbox::{
    Agent, AgentEffect, AgentLogKind, AgentStatus, AgentWorkReceipt, FirstMessageRecord, Worktree,
    WorktreeStatus,
};
use layer3_adapter::{
    codex::{render_open_agent_plan, CodexConfig},
    wire::v4::{
        CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest, MutationProvenance,
        OpenAgentCompleteRequest, RuntimeIdentity, WorkspacePlan, WorktreeTarget,
    },
    AgentHomeRequest,
};

use crate::sandbox::reconciliation::SandboxReconciler;
use crate::sandbox::runtime_mapping::runtime_options;

#[tokio::test]
async fn restart_during_every_pause_and_revive_boundary_preserves_two_conversations_and_worktrees()
{
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let mut active = harness.drive_active(&created.id, now).await;
    let revision = active.revision;
    active.runtime.as_mut().unwrap().runtime_version = image();
    active.revision += 1;
    harness
        .store
        .save_sandbox(revision, active.clone())
        .await
        .unwrap();
    let first = prepare_replay_agent(&harness, &active, now, 1).await;
    let second = prepare_replay_agent(&harness, &active, now, 2).await;
    let original = harness
        .backend
        .snapshot(&RuntimeHandle(
            active.runtime.as_ref().unwrap().runtime_id.clone(),
        ))
        .await
        .unwrap();
    let pause_at = now + Duration::from_secs(1);
    admit_replay_operation(
        &harness,
        SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(pause_at),
            None,
        ),
        MajorOpKind::PauseSandbox,
    )
    .await;
    for _ in 0..4 {
        restarted_worker(&harness, pause_at)
            .await
            .run_one(&active.id, pause_at)
            .await
            .unwrap();
    }
    let paused = harness.stored(&active.id).await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(
        paused
            .lifecycle
            .checkpoints
            .latest
            .as_ref()
            .unwrap()
            .conversations
            .len(),
        2
    );
    assert_eq!(
        harness
            .store
            .get_agent(&first.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Paused
    );
    assert_eq!(
        harness
            .store
            .get_agent(&second.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Paused
    );

    let revive_at = pause_at + Duration::from_secs(1);
    admit_replay_operation(
        &harness,
        SandboxLifecycleCommand::revive(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(revive_at),
            SandboxReviveCause::ExplicitRequest,
        ),
        MajorOpKind::ReviveSandbox,
    )
    .await;
    for _ in 0..8 {
        restarted_worker(&harness, revive_at)
            .await
            .run_one(&active.id, revive_at)
            .await
            .unwrap();
    }
    let revived = harness.stored(&active.id).await;
    assert_eq!(revived.status, SandboxStatus::Active);
    let restored = harness
        .backend
        .snapshot(&RuntimeHandle(revived.runtime.unwrap().runtime_id))
        .await
        .unwrap();
    assert_eq!(restored.worktrees, original.worktrees);
    assert_eq!(restored.homes, original.homes);
    assert_eq!(restored.agents.len(), 2);
    for before in [first, second] {
        let after = harness.store.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(after.status, AgentStatus::Ready);
        assert_eq!(after.worktree_id, before.worktree_id);
        assert_eq!(
            after.conversation.conversation_id,
            before.conversation.conversation_id
        );
        assert!(after.conversation.runtime_generation > before.conversation.runtime_generation);
    }
}

#[tokio::test]
async fn checkpoint_conversations_stopped_after_capture_do_not_prevent_reopening_current_live_agents(
) {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    let live = prepare_replay_agent(&harness, &active, now, 1).await;
    let stopped = prepare_replay_agent(&harness, &active, now, 2).await;
    let pause_at = now + Duration::from_secs(1);
    admit_replay_operation(
        &harness,
        SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(pause_at),
            None,
        ),
        MajorOpKind::PauseSandbox,
    )
    .await;
    for _ in 0..4 {
        harness.run(&active.id, pause_at).await;
    }
    let mut stopped = harness.store.get_agent(&stopped.id).await.unwrap().unwrap();
    let revision = stopped.revision;
    stopped
        .transition(
            AgentStatus::Stopped,
            rfc3339_at(pause_at),
            Some(layer2_core::sandbox::AgentStopReason::Owner),
        )
        .unwrap();
    harness.store.save_agent(revision, stopped).await.unwrap();
    let mut live = harness.store.get_agent(&live.id).await.unwrap().unwrap();
    let revision = live.revision;
    live.conversation.first_message = Some(
        FirstMessageRecord::new("unattempted-first", "First input", rfc3339_at(pause_at)).unwrap(),
    );
    live.revision += 1;
    harness
        .store
        .save_agent(revision, live.clone())
        .await
        .unwrap();
    let revive_at = pause_at + Duration::from_secs(1);
    admit_replay_operation(
        &harness,
        SandboxLifecycleCommand::revive(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(revive_at),
            SandboxReviveCause::ExplicitRequest,
        ),
        MajorOpKind::ReviveSandbox,
    )
    .await;
    for _ in 0..6 {
        harness.run(&active.id, revive_at).await;
    }
    let reopened = harness.store.get_agent(&live.id).await.unwrap().unwrap();
    assert_eq!(reopened.status, AgentStatus::Ready);
    assert!(
        reopened.conversation.first_message.as_ref().is_some_and(
            |message| message.state == layer2_core::sandbox::FirstMessageDelivery::Queued
        )
    );
    assert!(reopened.conversation.active_turn.is_none());
    assert_eq!(
        reopened.conversation.first_message,
        live.conversation.first_message
    );
    assert_eq!(
        reopened.conversation.conversation_id,
        live.conversation.conversation_id
    );
}

async fn admit_replay_operation(
    harness: &Harness,
    command: SandboxLifecycleCommand,
    expected_kind: MajorOpKind,
) {
    let SandboxLifecycleCommandResult::Accepted(admitted) = harness
        .store
        .schedule_sandbox_lifecycle(command)
        .await
        .unwrap()
    else {
        panic!("expected a numbered {expected_kind:?} admission");
    };
    assert_eq!(
        admitted.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    let lease = admitted.sandbox.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, expected_kind);
    assert_eq!(
        lease.phase,
        layer2_core::sandbox::lifecycle::OpExecPhase::Executing
    );
    let persisted = harness.stored(&admitted.sandbox.id).await;
    assert_eq!(persisted.in_flight_operation(), Some(lease));
}

fn image() -> String {
    CodexSandboxSpec::default().deployment.image.uri
}

mod connection_recovery_tests;
mod creation_revival;

pub(super) fn workspace_for(agent: &Agent, now: SystemTime) -> layer2_core::sandbox::Workspace {
    creation_revival::workspace_for(agent, now)
}
mod service_access;

pub(super) async fn restarted_worker(harness: &Harness, now: SystemTime) -> Arc<SandboxWorker> {
    let adapter = harness.adapter.clone();
    SandboxReconciler::new(
        harness.store.clone(),
        adapter.clone(),
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
    .initialize(now)
    .await
    .unwrap();
    let registry = Arc::new(LiveAgentRegistry::default());
    let worker = SandboxWorker::new(
        SandboxWorkerDependencies {
            store: harness.store.clone(),
            adapter,
            credentials: harness.credentials.clone(),
            workspaces: Arc::new(WorkspaceRecorder {
                actions: harness.actions.clone(),
            }),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(harness.store.clone()),
            operations: AgentOperationService::new(harness.store.clone(), registry),
        },
        SandboxWorkerConfig::new("restarted-worker", "test", image(), harness.policy.clone())
            .with_home_policy(Some(home_tests::home_policy())),
    );
    harness.install_numbered_fixture(&worker);
    worker
}

pub(super) async fn prepare_agent(
    harness: &Harness,
    sandbox: &Sandbox,
    now: SystemTime,
    number: u64,
) -> Agent {
    prepare_agent_with_conversation(harness, sandbox, now, number, None, None).await
}

async fn prepare_replay_agent(
    harness: &Harness,
    sandbox: &Sandbox,
    now: SystemTime,
    number: u64,
) -> Agent {
    prepare_agent_fixture(harness, sandbox, now, number, None, None, true).await
}

pub(super) async fn prepare_agent_with_conversation(
    harness: &Harness,
    sandbox: &Sandbox,
    now: SystemTime,
    number: u64,
    conversation: Option<String>,
    settings: Option<layer2_core::sandbox::AgentSettings>,
) -> Agent {
    prepare_agent_fixture(harness, sandbox, now, number, conversation, settings, false).await
}

async fn prepare_agent_fixture(
    harness: &Harness,
    sandbox: &Sandbox,
    now: SystemTime,
    number: u64,
    conversation: Option<String>,
    settings: Option<layer2_core::sandbox::AgentSettings>,
    persist_workspace: bool,
) -> Agent {
    let mut agent = lifecycle_queue_tests::ready_agent(sandbox, now);
    agent.conversation.settings = settings;
    agent.creation_key = format!("restore-agent-{number}");
    agent.work.next_fence = 3;
    let runtime = RuntimeHandle(sandbox.runtime.as_ref().unwrap().runtime_id.clone());
    let name = format!("project-{number}");
    let status = harness.adapter.runtime_status(&runtime).await.unwrap();
    let provenance = MutationProvenance {
        originating_fence: 1,
        runtime: RuntimeIdentity {
            sandbox_id: status.sandbox_id,
            generation: status.generation,
            home_identity: status.home_identity,
            boot_id: status.boot_id,
        },
        workspace_id: Some(agent.workspace_id.to_string()),
    };
    let workspace_operation =
        layer2_core::DeterministicKeyTree::new(agent.workspace_id.as_str(), "fixture-recovery", 1)
            .supervisor_operation_key("initialize_workspace");
    let workspace = harness
        .adapter
        .initialize_workspace(
            &runtime,
            &InitializeWorkspaceRequest::new_v4(
                1,
                InitializeWorkspacePayload {
                    rt_op_id: workspace_operation.to_string(),
                    workspace: WorkspacePlan {
                        workspace_id: agent.workspace_id.to_string(),
                        name: name.clone(),
                        source: layer3_adapter::WorkspaceSource::Init,
                        clone_depth: 1,
                        repository_connection_id: None,
                    },
                    setup: CommandPlan {
                        commands: vec![],
                        timeout_seconds: 10,
                        total_timeout_seconds: 10,
                        output_limit_bytes: 1024,
                    },
                },
                provenance.clone(),
            ),
        )
        .await
        .unwrap()
        .receipt
        .workspace;
    let mut worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: agent.workspace_id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: String::new(),
        base_commit: workspace.resolved_commit,
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };
    let open_operation =
        layer2_core::DeterministicKeyTree::new(agent.id.as_str(), "fixture-recovery", 2)
            .supervisor_operation_key("open_agent_complete");
    let home = AgentHomeRequest::new(
        open_operation.as_str(),
        runtime_options(&agent, sandbox, &worktree),
        String::new(),
        vec![],
    );
    let payload = render_open_agent_plan(
        &home,
        WorktreeTarget {
            workspace: workspace.name.clone(),
            name: worktree.name.clone(),
        },
        worktree.base_commit.clone(),
        &CodexConfig::default(),
    )
    .unwrap();
    let request_sha256 = layer2_core::profiles::content_digest(&payload).unwrap();
    let opened = harness
        .adapter
        .open_agent_complete(
            &runtime,
            &OpenAgentCompleteRequest::new_v4(
                2,
                payload,
                MutationProvenance {
                    originating_fence: 2,
                    ..provenance
                },
            ),
        )
        .await
        .unwrap();
    assert_eq!(opened.authority_fence, 2);
    assert_eq!(opened.receipt.rt_op_id, open_operation.as_str());
    assert_eq!(
        opened.receipt.resources.agent_id.as_str(),
        agent.id.as_str()
    );
    assert_eq!(opened.receipt.resources.worktree_path, worktree.path);
    assert_eq!(opened.receipt.resources.base_commit, worktree.base_commit);
    worktree.branch = opened.receipt.resources.branch;
    let native_conversation = opened.receipt.conversation_id.to_string();
    if conversation.is_some() {
        assert!(
            uuid::Uuid::parse_str(&native_conversation).is_ok(),
            "native history fixtures require a UUID-backed conversation"
        );
    }
    agent.work.receipts.push(AgentWorkReceipt {
        effect: AgentEffect::OpenConversation,
        operation_id: open_operation.to_string(),
        request_sha256,
        completed_at: rfc3339_at(now),
    });
    agent.conversation.conversation_id = Some(native_conversation);
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.last_seq = 2;
    if persist_workspace {
        let mut row = workspace_for(&agent, now);
        row.name.clone_from(&workspace.name);
        row.path = workspace.path;
        row.resolved_commit = Some(worktree.base_commit.clone());
        row.profile.content.name.clone_from(&row.name);
        row.profile.content.location = WorkspaceLocation::Directory {
            name: row.name.clone(),
        };
        row.profile.digest = layer2_core::profiles::content_digest(&row.profile.content).unwrap();
        harness.store.create_workspace(row).await.unwrap();
    }
    harness.store.create_worktree(worktree).await.unwrap();
    harness.store.create_agent(agent.clone()).await.unwrap();
    for kind in [
        AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            runtime_generation: 1,
        },
    ] {
        harness
            .store
            .append_agent_log(&agent.id, rfc3339_at(now), kind)
            .await
            .unwrap();
    }
    harness.store.get_agent(&agent.id).await.unwrap().unwrap()
}

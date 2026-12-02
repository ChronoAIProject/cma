use super::*;

use layer2_core::sandbox::store::{AgentLogStore, AgentStore, WorkspaceStore, WorktreeStore};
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

use super::native_suspension_tests::FencedNativeFixture;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restart_during_every_pause_and_revive_boundary_preserves_two_conversations_and_worktrees()
{
    let mut fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image())
        .await;
    let now = SystemTime::now();
    let first = prepare_retained_agent(&mut fixture, &active, now, 1).await;
    let second = prepare_retained_agent(&mut fixture, &active, now, 2).await;
    let original = fixture.backend().snapshot().await;
    assert_eq!(original.agents.len(), 2);

    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(now),
            None,
        ))
        .await
        .unwrap();
    let admission = fixture.stored(&active.id).await;
    assert_eq!(admission.status, SandboxStatus::Pausing);
    let pause_lease = admission.in_flight_operation().unwrap();
    assert_eq!(pause_lease.op_kind, MajorOpKind::PauseSandbox);

    fixture.backend().lose_suspend.store(true, Ordering::SeqCst);
    assert!(fixture
        .worker(&image())
        .run_one(&active.id, SystemTime::now())
        .await
        .unwrap());
    let interrupted = fixture.stored(&active.id).await;
    assert_eq!(interrupted.status, SandboxStatus::Pausing);
    assert_eq!(
        interrupted.in_flight_operation().unwrap().op_id,
        pause_lease.op_id
    );
    assert_eq!(interrupted.lifecycle.home, active.lifecycle.home);

    let paused = fixture
        .drive(&active.id, SandboxStatus::Paused, &image())
        .await;
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        paused.lifecycle.suspended_runtime.as_deref(),
        active.runtime.as_ref()
    );
    let parked_events = fixture
        .store
        .sandbox_events(&active.id, 0, 100)
        .await
        .unwrap();
    let parked: Vec<_> = parked_events
        .iter()
        .filter_map(|event| match &event.kind {
            SandboxEventKind::AgentStatusChanged {
                agent_id,
                to: AgentStatus::Paused,
                ..
            } => Some(agent_id),
            _ => None,
        })
        .collect();
    assert_eq!(parked.len(), 2);
    for before in [&first, &second] {
        assert!(parked.contains(&&before.id));
        let after = fixture.store.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(after.status, AgentStatus::Paused);
        assert_eq!(after.worktree_id, before.worktree_id);
        assert_eq!(
            after.conversation.conversation_id,
            before.conversation.conversation_id
        );
    }

    admit_retained_revive(&fixture, &paused).await;
    let admission = fixture.stored(&active.id).await;
    assert_eq!(admission.status, SandboxStatus::Reviving);
    let revive_lease = admission.in_flight_operation().unwrap();
    assert_eq!(revive_lease.op_kind, MajorOpKind::ReviveSandbox);
    assert!(revive_lease.op_fence > pause_lease.op_fence);

    fixture.backend().lose_resume.store(true, Ordering::SeqCst);
    assert!(fixture
        .worker(&image())
        .run_one(&active.id, SystemTime::now())
        .await
        .unwrap());
    let interrupted = fixture.stored(&active.id).await;
    assert_eq!(interrupted.status, SandboxStatus::Reviving);
    assert_eq!(
        interrupted.in_flight_operation().unwrap().op_id,
        revive_lease.op_id
    );
    assert_eq!(interrupted.lifecycle.home, active.lifecycle.home);

    let revived = fixture
        .drive(&active.id, SandboxStatus::Active, &image())
        .await;
    assert_eq!(revived.lifecycle.home, active.lifecycle.home);
    let restored = fixture.backend().snapshot().await;
    assert_eq!(restored.worktrees, original.worktrees);
    assert_eq!(restored.homes, original.homes);
    assert_eq!(restored.agents.len(), 2);
    for before in [first, second] {
        let after = fixture.store.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(after.status, AgentStatus::Ready);
        assert_eq!(after.worktree_id, before.worktree_id);
        assert_eq!(
            after.conversation.conversation_id,
            before.conversation.conversation_id
        );
        assert!(after.conversation.runtime_generation > before.conversation.runtime_generation);
    }
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn checkpoint_conversations_stopped_after_capture_do_not_prevent_reopening_current_live_agents(
) {
    let mut fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image())
        .await;
    let now = SystemTime::now();
    let live = prepare_retained_agent(&mut fixture, &active, now, 1).await;
    let stopped = prepare_retained_agent(&mut fixture, &active, now, 2).await;
    let paused = fixture.pause(&active).await;
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert_eq!(paused.retained_runtime_binding(), active.runtime.as_ref());

    let mut stopped = fixture.store.get_agent(&stopped.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Paused);
    let revision = stopped.revision;
    let at = layer2_core::now_rfc3339();
    stopped
        .transition(
            AgentStatus::Stopped,
            at.clone(),
            Some(layer2_core::sandbox::AgentStopReason::Owner),
        )
        .unwrap();
    fixture
        .store
        .save_agent(revision, stopped.clone())
        .await
        .unwrap();

    let mut live = fixture.store.get_agent(&live.id).await.unwrap().unwrap();
    assert_eq!(live.status, AgentStatus::Paused);
    let revision = live.revision;
    live.conversation.first_message =
        Some(FirstMessageRecord::new("unattempted-first", "First input", at).unwrap());
    live.revision += 1;
    fixture
        .store
        .save_agent(revision, live.clone())
        .await
        .unwrap();

    admit_retained_revive(&fixture, &paused).await;
    let revived = fixture
        .drive(&active.id, SandboxStatus::Active, &image())
        .await;
    assert_eq!(revived.lifecycle.home, active.lifecycle.home);
    let reopened = fixture.store.get_agent(&live.id).await.unwrap().unwrap();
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
    assert_eq!(
        fixture.store.get_agent(&stopped.id).await.unwrap(),
        Some(stopped)
    );
    assert_eq!(fixture.backend().snapshot().await.agents.len(), 1);
    fixture.finish().await;
}

async fn prepare_retained_agent(
    fixture: &mut FencedNativeFixture,
    active: &Sandbox,
    now: SystemTime,
    number: u64,
) -> Agent {
    let agent = fixture.prepare_agent(active, now, number).await;
    let worktree = fixture
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let mut workspace = workspace_for(&agent, now);
    let name = format!("project-{number}");
    workspace.name.clone_from(&name);
    workspace.path = worktree.path.split_once("/.worktrees/").unwrap().0.into();
    workspace.resolved_commit = worktree.base_commit;
    workspace.profile.content.name.clone_from(&name);
    workspace.profile.content.location = WorkspaceLocation::Directory { name };
    workspace.profile.digest =
        layer2_core::profiles::content_digest(&workspace.profile.content).unwrap();
    fixture.store.create_workspace(workspace).await.unwrap();
    agent
}

async fn admit_retained_revive(fixture: &FencedNativeFixture, paused: &Sandbox) {
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            layer2_core::now_rfc3339(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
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
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(CodexAdapter::with_backend(
        harness.backend.clone(),
        CodexSandboxSpec::default(),
    ));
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
    SandboxWorker::new(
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
        SandboxWorkerConfig::new("restarted-worker", "test", image(), harness.policy.clone()),
    )
}

pub(super) async fn prepare_agent(
    harness: &Harness,
    sandbox: &Sandbox,
    now: SystemTime,
    number: u64,
) -> Agent {
    prepare_agent_with_conversation(harness, sandbox, now, number, None, None).await
}

pub(super) async fn prepare_agent_with_conversation(
    harness: &Harness,
    sandbox: &Sandbox,
    now: SystemTime,
    number: u64,
    conversation: Option<String>,
    settings: Option<layer2_core::sandbox::AgentSettings>,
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
            workspace: workspace.name,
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

use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    AgentControlStore, AgentControlTarget, AgentStopRequest, SandboxLifecycleAgentScope,
    SandboxLifecycleExecutionStore, SandboxLifecycleMutation, SandboxMutationGuard,
};

mod local_route;

pub(super) async fn guarded_pause(harness: &Harness, now: SystemTime) -> Sandbox {
    let at = rfc3339_at(now);
    let active = harness
        .store
        .get_sandbox(&harness.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let now_ms = i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let lease = ActiveOpLease::successor(
        active.operation_lease(),
        "fixture-removal-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-agent-worker".into(),
        now_ms,
    )
    .unwrap();
    let mut pausing = active.clone();
    pausing
        .begin_pause(at.clone(), None, lease.clone())
        .unwrap();
    harness
        .store
        .save_sandbox(active.revision, pausing.clone())
        .await
        .unwrap();

    let mut paused = pausing.clone();
    paused
        .complete_lifecycle_runtime_suspension(&lease.owner_member, lease.op_fence, at.clone())
        .unwrap();
    let mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&pausing),
        sandbox: paused.clone(),
        agents: Vec::new(),
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: at,
        events: vec![SandboxEventKind::StatusChanged {
            from: SandboxStatus::Pausing,
            to: SandboxStatus::Paused,
        }],
    };
    let mut stale = mutation.clone();
    stale.guard.op_lease.as_mut().unwrap().op_fence += 1;
    assert_eq!(
        harness.store.commit_sandbox_lifecycle(stale).await,
        Err(SandboxStoreError::Conflict)
    );
    harness
        .store
        .commit_sandbox_lifecycle(mutation)
        .await
        .unwrap();
    assert_eq!(paused.workspace_offline_pause_fence(), Some(lease.op_fence));
    paused
}

#[tokio::test]
async fn active_workspace_removal_stops_and_deletes_a_paused_agent() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let mut child = settlement_fixture::admit_ready_agent(&harness, "paused-child").await;
    let original_revision = child.revision;
    let at = rfc3339_at(SystemTime::now());
    child
        .transition(AgentStatus::Paused, at.clone(), None)
        .unwrap();
    harness
        .store
        .save_agent(original_revision, child.clone())
        .await
        .unwrap();
    let request = || AgentStopRequest {
        target: AgentControlTarget::from(&child),
        reason: AgentStopReason::Owner,
        requested_at: at.clone(),
    };
    assert!(harness.store.schedule_agent_stop(request()).await.is_err());
    assert_workspace_child_removal(&harness, &child).await;
}

#[tokio::test]
async fn paused_workspace_removal_refuses_a_parent_without_pause_custody() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let child = harness.admit("unproved-offline-removal", Vec::new()).await;
    let store = &harness.store;
    let workspace = store
        .get_workspace(&harness.workspace.id)
        .await
        .unwrap()
        .unwrap();
    let mut parent = store
        .get_sandbox(&workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = parent.revision;
    parent.status = SandboxStatus::Paused;
    parent.runtime = None;
    parent.revision += 1;
    assert!(parent.operation_lease().is_none());
    store.save_sandbox(revision, parent.clone()).await.unwrap();
    let events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    let requests = harness.backend.requests().await.len();
    assert_eq!(
        store
            .begin_workspace_removal(
                &workspace.id,
                &workspace.owner,
                rfc3339_at(SystemTime::now())
            )
            .await,
        Err(SandboxStoreError::WorkspaceRemovalSandboxPaused)
    );
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap().as_ref(),
        Some(&workspace)
    );
    assert_eq!(harness.stored(&child.id).await, child);
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
        events
    );
    assert!(store
        .pending_workspace_removal_paths(&parent)
        .unwrap()
        .is_empty());
    assert_eq!(harness.backend.requests().await.len(), requests);
}

#[tokio::test]
async fn active_workspace_removal_rejects_an_unpublished_child_delete() {
    use layer2_core::sandbox::store::AgentDeleteRequest;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let store = &harness.store;
    let genuine = settlement_fixture::admit_ready_agent(&harness, "published-delete").await;
    let mut unproved = settlement_fixture::admit_ready_agent(&harness, "unpublished-delete").await;
    let at = rfc3339_at(SystemTime::now());
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&genuine),
            reason: AgentStopReason::Owner,
            requested_at: at.clone(),
        })
        .await
        .unwrap();
    settlement_fixture::settle_memory_removal_control(&harness, &genuine.id).await;
    store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&harness.stored(&genuine.id).await),
            requested_at: at.clone(),
        })
        .await
        .unwrap();
    settlement_fixture::settle_memory_removal_control(&harness, &genuine.id).await;
    assert_eq!(
        harness.stored(&genuine.id).await.status,
        AgentStatus::Deleted
    );

    unproved.status = AgentStatus::Deleted;
    unproved.deleted_at = Some(at.clone());
    unproved.revision += 1;
    store
        .save_agent(unproved.revision - 1, unproved.clone())
        .await
        .unwrap();
    let mut tree = store
        .get_worktree(&unproved.worktree_id)
        .await
        .unwrap()
        .unwrap();
    tree.status = WorktreeStatus::Removed;
    tree.revision += 1;
    store
        .save_worktree(tree.revision - 1, tree.clone())
        .await
        .unwrap();

    let workspace = store
        .begin_workspace_removal(&genuine.workspace_id, &genuine.owner, at)
        .await
        .unwrap();
    let mut config = WorkspaceWorkerConfig::new("workspace-cascade", DEPLOYMENT_ID);
    config.retry_delay = Duration::ZERO;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let worker = WorkspaceWorker::new_recording_removals(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: harness.adapter.clone(),
        },
        config,
        requests.clone(),
    );
    for associate in [Some(unproved.id.clone()), None] {
        if tree.agent_id != associate {
            tree.agent_id = associate;
            tree.revision += 1;
            store
                .save_worktree(tree.revision - 1, tree.clone())
                .await
                .unwrap();
        }
        assert_eq!(
            worker.run_one(&workspace.id, SystemTime::now()).await,
            Err(SandboxStoreError::Conflict)
        );
        let remaining = store.get_workspace(&workspace.id).await.unwrap().unwrap();
        assert_eq!(remaining.status, WorkspaceStatus::Removing);
        assert!(remaining.removed_at.is_none());
        let parent = store
            .get_sandbox(&workspace.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert!(store
            .pending_workspace_removal_paths(&parent)
            .unwrap()
            .is_empty());
        assert!(requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn paused_workspace_removal_requires_original_worktree_materialization() {
    use crate::sandbox::agent_worker_tests::startup_scheduling_tests::{
        claim_memory_startup, memory_startup_receipt,
    };
    use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
    use layer2_core::sandbox::binding::{
        BindingConversationState, BindingState, BindingStore as _,
    };
    use layer2_core::sandbox::store::AgentStartupPublication;
    use layer2_core::sandbox::QueuedAgentMessage;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let store = &harness.store;
    let admitted = harness.admit("original-open", Vec::new()).await;
    let claim = claim_memory_startup(&harness, &admitted).await;
    let proof = memory_startup_receipt(&harness, &claim).await;
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(SystemTime::now()))
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let mut materialized = harness.stored(&admitted.id).await;
    let at = rfc3339_at(SystemTime::now());
    let revision = materialized.revision;
    materialized
        .transition(AgentStatus::Working, at.clone(), None)
        .unwrap();
    let queued = store
        .append_agent_log(
            &materialized.id,
            at.clone(),
            AgentLogKind::OwnerMessage {
                content: "Keep this pending until the current turn closes.".into(),
            },
        )
        .await
        .unwrap();
    materialized.conversation.queued_messages.push(
        QueuedAgentMessage::new(
            queued.seq,
            "Keep this pending until the current turn closes.".into(),
            at.clone(),
        )
        .unwrap(),
    );
    let turn = queued.seq + 1;
    let started = store
        .append_agent_log(
            &materialized.id,
            at,
            AgentLogKind::TurnStarted {
                turn_sequence: turn,
                origin_key: None,
                model: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(started.seq, turn);
    materialized.conversation.active_turn = Some(turn);
    materialized.conversation.last_seq = turn;
    store
        .save_agent(revision, materialized.clone())
        .await
        .unwrap();
    let fresh = harness.admit("never-dispatched", Vec::new()).await;
    let mut materialized_tree = store
        .get_worktree(&materialized.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let mut fresh_tree = store
        .get_worktree(&fresh.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let original_branch = materialized_tree.branch.clone();
    let active = store
        .get_sandbox(&materialized.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let command = reserve_offline_command(store, &materialized, &active).await;
    let command_id = &command.receipt.envelope.command_id;
    assert_eq!(command.status, AgentResponseStatus::Queued);
    let (binding, conversation) =
        local_route::seed(store, &materialized, "offline-memory-target").await;
    let other = Harness::with_store_services_home(
        store.clone(),
        Arc::new(EmptyAgentSkillResolver),
        2,
        None,
        true,
    )
    .await;
    let other_agent = settlement_fixture::admit_ready_agent(&other, "other-route").await;
    let (other_binding, other_conversation) =
        local_route::seed(store, &other_agent, "offline-memory-other").await;
    let read_binding = || store.binding(&binding.binding_id);
    let read_conversation = || {
        store.binding_conversation(
            &binding.binding_id,
            binding.generation,
            &conversation.conversation_id,
        )
    };
    let parent = guarded_pause(&harness, SystemTime::now()).await;
    let workspace = store
        .get_workspace(&harness.workspace.id)
        .await
        .unwrap()
        .unwrap();
    let now = rfc3339_at(SystemTime::now());
    let events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    let requests = harness.backend.requests().await.len();

    for wrong_identity in [true, false] {
        let tree = if wrong_identity {
            materialized_tree.branch = format!("{original_branch}-alternate");
            &mut materialized_tree
        } else {
            materialized_tree.branch = original_branch.clone();
            materialized_tree.revision += 1;
            store
                .save_worktree(materialized_tree.revision - 1, materialized_tree.clone())
                .await
                .unwrap();
            fresh_tree.status = WorktreeStatus::Ready;
            &mut fresh_tree
        };
        tree.revision += 1;
        store
            .save_worktree(tree.revision - 1, tree.clone())
            .await
            .unwrap();
        assert_eq!(
            store
                .begin_workspace_removal(&workspace.id, &workspace.owner, now.clone())
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            store.get_workspace(&workspace.id).await.unwrap().as_ref(),
            Some(&workspace)
        );
        assert_eq!(harness.stored(&materialized.id).await, materialized);
        assert_eq!(harness.stored(&fresh.id).await, fresh);
        assert_eq!(
            store.get_command(command_id).await.unwrap().as_ref(),
            Some(&command)
        );
        assert_eq!(read_binding().await.unwrap().as_ref(), Some(&binding));
        assert_eq!(
            read_conversation().await.unwrap().as_ref(),
            Some(&conversation)
        );
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
            events
        );
        assert!(store
            .pending_workspace_removal_paths(&parent)
            .unwrap()
            .is_empty());
        assert_eq!(harness.backend.requests().await.len(), requests);
    }

    fresh_tree.status = WorktreeStatus::Creating;
    fresh_tree.revision += 1;
    store
        .save_worktree(fresh_tree.revision - 1, fresh_tree)
        .await
        .unwrap();
    let removed = store
        .begin_workspace_removal(&workspace.id, &workspace.owner, now.clone())
        .await
        .unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    let deleted = harness.stored(&materialized.id).await;
    assert!(deleted.conversation.active_turn.is_none());
    assert!(deleted.conversation.queued_messages.is_empty());
    let terminal = store.agent_log(&materialized.id, turn, 10).await.unwrap();
    assert_eq!(terminal.len(), 2);
    assert_eq!(terminal[0].seq, turn + 1);
    assert_eq!(
        terminal[0].kind,
        AgentLogKind::TurnInterrupted {
            turn_sequence: turn
        }
    );
    assert_eq!(terminal[1].seq, turn + 2);
    assert_eq!(terminal[1].kind, AgentLogKind::Deleted);
    let interrupted = store.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(interrupted.status, AgentResponseStatus::Cancelled);
    assert_eq!(interrupted.revision, command.revision + 1);
    assert!(interrupted.work.lease.is_none());
    let retired = read_binding().await.unwrap().unwrap();
    let retiring = read_conversation().await.unwrap().unwrap();
    assert_eq!(retired.state, BindingState::Retired);
    assert_eq!(retired.revision, binding.revision + 1);
    assert_eq!(retiring.state, BindingConversationState::Retiring);
    assert_eq!(retiring.revision, conversation.revision + 1);
    let paths = store.pending_workspace_removal_paths(&parent).unwrap();
    assert_eq!(
        paths
            .iter()
            .filter(|(_, path)| path == &materialized_tree.path)
            .count(),
        1
    );
    assert!(paths.contains(&(proof.effect_key, materialized_tree.path)));
    assert_eq!(
        store
            .begin_workspace_removal(&workspace.id, &workspace.owner, now)
            .await
            .unwrap(),
        removed
    );
    assert_eq!(
        store.agent_log(&materialized.id, turn, 10).await.unwrap(),
        terminal
    );
    assert_eq!(
        store.get_command(command_id).await.unwrap(),
        Some(interrupted)
    );
    assert_eq!(read_binding().await.unwrap(), Some(retired));
    assert_eq!(read_conversation().await.unwrap(), Some(retiring));
    assert_eq!(other.stored(&other_agent.id).await, other_agent);
    assert_eq!(
        store
            .binding(&other_binding.binding_id)
            .await
            .unwrap()
            .as_ref(),
        Some(&other_binding)
    );
    assert_eq!(
        store
            .binding_conversation(
                &other_binding.binding_id,
                other_binding.generation,
                &other_conversation.conversation_id,
            )
            .await
            .unwrap(),
        Some(other_conversation)
    );
    assert_eq!(harness.backend.requests().await.len(), requests);
}

async fn reserve_offline_command(
    store: &layer2_core::sandbox::store::InMemorySandboxStore,
    agent: &Agent,
    parent: &Sandbox,
) -> layer2_core::sandbox::agent_io::AdmittedAgentCommand {
    use layer2_core::ids::{AgentCommandId, AgentResponseId};
    use layer2_core::resource_access::ResourcePolicyFence;
    use layer2_core::sandbox::agent_io::{
        command_key_digest, AgentActor, AgentAuthorizationRevision, AgentCommand,
        AgentCommandEnvelope, AgentCommandSource, AgentCommandStore, AgentOwner, AgentSourceKind,
        CommandReservation, CommandReservationResult, AGENT_IO_SCHEMA_VERSION,
    };

    let now = SystemTime::now();
    let command = AgentCommand::message("Wait for the current turn.");
    let reservation = CommandReservation {
        binding: None,
        authority_deadline: None,
        admission_audit: None,
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: AgentCommandId::generate(),
            agent_id: agent.id.clone(),
            owner: AgentOwner::Person {
                subject: agent.owner.clone(),
            },
            actor: AgentActor::Human {
                subject: agent.owner.clone(),
            },
            source: AgentCommandSource {
                kind: AgentSourceKind::UserInterface,
                reference: "workspace-removal".into(),
            },
            correlation_id: "offline-command".into(),
            request_fingerprint: command.fingerprint().unwrap(),
            authorization: AgentAuthorizationRevision {
                replay_principal: None,
                authority_id: "personal-owner".into(),
                policy_revision: 1,
                grant_revision: None,
            },
            command,
        },
        key_sha256: command_key_digest("offline-command").unwrap(),
        response_id: Some(AgentResponseId::generate()),
        admitted_at: rfc3339_at(now),
        queue_deadline: rfc3339_at(now + Duration::from_secs(120)),
        queue_capacity: 2,
        expected_agent_revision: agent.revision,
        parent: SandboxMutationGuard::capture(parent),
        policy: ResourcePolicyFence {
            sandbox_id: parent.id.clone(),
            sandbox_created_at: parent.created_at.clone(),
            policy_revision: 0,
        },
    };
    let CommandReservationResult::Created(record) =
        store.reserve_command(reservation).await.unwrap()
    else {
        panic!("the fixture must admit an ordinary queued command");
    };
    *record
}

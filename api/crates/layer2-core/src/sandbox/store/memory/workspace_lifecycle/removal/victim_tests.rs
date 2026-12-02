use super::*;
use crate::profiles::WorkspaceProfileRef;
use crate::sandbox::lifecycle_test_support::{agent, sandbox, NOW};
use crate::sandbox::store::workspace_worker::tests::workspace;
use crate::WorkspaceProfileId;

#[test]
fn workspace_removal_keeps_exact_agent_and_worktree_victims() {
    let parent = sandbox();
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_removal_victims".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Removing;
    let mut child = agent("agt_original", "original-conversation", 1);
    child.workspace_id = workspace.id.clone();
    let tree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(child.id.clone()),
        revision: 1,
    };
    let mut state = State::default();
    state.agents.insert(child.id.clone(), child.clone());
    state.worktrees.insert(tree.id.clone(), tree.clone());
    let mut effect =
        WorkspaceEffectState::admitted(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
    (effect.agents, effect.worktrees) = workspace_victims(&state, &workspace);
    assert!(victims_match(&state, &workspace, &effect));

    let mut substitute = child.clone();
    substitute.id = AgentId("agt_replacement".into());
    state
        .agents
        .insert(substitute.id.clone(), substitute.clone());
    assert!(!victims_match(&state, &workspace, &effect));
    state.agents.remove(&child.id).unwrap();
    assert!(!victims_match(&state, &workspace, &effect));
    state.agents.remove(&substitute.id).unwrap();
    assert!(!victims_match(&state, &workspace, &effect));
    state.agents.insert(child.id.clone(), child);

    let mut substitute = tree.clone();
    substitute.id = WorktreeId("wkt_same_path".into());
    state
        .worktrees
        .insert(substitute.id.clone(), substitute.clone());
    assert!(!victims_match(&state, &workspace, &effect));
    state.worktrees.remove(&tree.id).unwrap();
    assert!(!victims_match(&state, &workspace, &effect));
    state.worktrees.remove(&substitute.id).unwrap();
    assert!(!victims_match(&state, &workspace, &effect));

    let mut wrongly_linked = tree.clone();
    wrongly_linked.agent_id = None;
    state.worktrees.insert(tree.id.clone(), wrongly_linked);
    assert!(!victims_match(&state, &workspace, &effect));
    state.worktrees.insert(tree.id.clone(), tree);
    assert!(victims_match(&state, &workspace, &effect));
}

#[test]
fn workspace_removal_requires_the_guarded_memory_delete_publication() {
    let mut child = agent("agt_delete_publication", "original-conversation", 1);
    child.status = AgentStatus::Deleted;
    child.deleted_at = Some(NOW.to_owned());
    child.work.settle(NOW.to_owned());
    let tree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: child.workspace_id.clone(),
        sandbox_id: child.sandbox_id.clone(),
        owner: child.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: Some(child.id.clone()),
        revision: 1,
    };
    let mut state = State::default();
    state.worktrees.insert(tree.id.clone(), tree.clone());
    assert!(!qualified_child_delete(&state, &child));
    state.agent_logs.insert(
        child.id.clone(),
        vec![AgentLogEntry {
            agent_id: child.id.clone(),
            seq: child.conversation.last_seq,
            appended_at: NOW.into(),
            kind: AgentLogKind::Deleted,
        }],
    );
    assert!(qualified_child_delete(&state, &child));

    let lease = ActiveOpLease::successor(
        None,
        "exact-delete".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        1,
    )
    .unwrap();
    let mut executing = child.clone();
    executing.status = AgentStatus::Deleting;
    executing.hydrate_operation_lease(Some(lease.clone()));
    state.agents.insert(executing.id.clone(), executing.clone());
    assert!(!qualified_child_delete(&state, &executing));

    child.hydrate_operation_fence(lease.op_fence);
    child.revision += 1;
    assert!(!qualified_child_delete(&state, &child));
    let mut wrong_operation = lease.clone();
    wrong_operation.op_id = "different-delete".into();
    for wrong_lease in [wrong_operation, {
        let mut wrong_fence = lease.clone();
        wrong_fence.op_fence += 1;
        wrong_fence
    }] {
        assert_eq!(
            record_agent_delete_witness(&mut state, &wrong_lease, &child),
            Err(SandboxStoreError::Conflict)
        );
        assert!(!state.agent_delete_witnesses.contains_key(&child.id));
        assert_eq!(state.agents.get(&child.id), Some(&executing));
    }
    record_agent_delete_witness(&mut state, &lease, &child).unwrap();
    state.agents.insert(child.id.clone(), child.clone());
    assert!(qualified_child_delete(&state, &child));

    let mut other = child.clone();
    other.hydrate_operation_fence(lease.op_fence + 1);
    assert!(!qualified_child_delete(&state, &other));
    let mut other = child.clone();
    other.revision += 1;
    assert!(!qualified_child_delete(&state, &other));
    let mut other = tree.clone();
    other.revision += 1;
    state.worktrees.insert(tree.id.clone(), other);
    assert!(!qualified_child_delete(&state, &child));
    state.worktrees.remove(&tree.id);
    assert!(!qualified_child_delete(&state, &child));
    state.worktrees.insert(tree.id.clone(), tree);
    assert!(qualified_child_delete(&state, &child));
}

#[test]
fn retired_workspace_removal_requires_terminal_orphan_worktree() {
    let mut parent = sandbox();
    parent.status = SandboxStatus::Retired;
    parent.runtime = None;
    parent.retired_at = Some(NOW.into());
    assert!(offline_parent(&parent));
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_retired_orphan".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Removing;
    let tree = Worktree {
        id: WorktreeId("wkt_retired_orphan".into()),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: None,
        revision: 1,
    };
    let mut state = State::default();
    state.sandboxes.insert(parent.id.clone(), parent.clone());
    state
        .workspaces
        .insert(workspace.id.clone(), workspace.clone());
    state.worktrees.insert(tree.id.clone(), tree.clone());
    let mut effect =
        WorkspaceEffectState::admitted(None, &workspace, MajorOpKind::RemoveWorkspace, 0).unwrap();
    effect.worktrees.push(tree.id.clone());
    state.workspace_effects.insert(workspace.id.clone(), effect);

    assert_eq!(
        settle_offline_memory(&mut state, &workspace, NOW),
        Err(SandboxStoreError::SandboxNotReady)
    );
    assert_eq!(state.workspaces.get(&workspace.id), Some(&workspace));
    assert_eq!(state.worktrees.get(&tree.id), Some(&tree));
    assert!(state.sandbox_events.get(&parent.id).is_none());

    let mut settled = tree;
    settled.revision += 1;
    settled.status = WorktreeStatus::Removed;
    state.worktrees.insert(settled.id.clone(), settled.clone());
    assert_eq!(
        settle_offline_memory(&mut state, &workspace, NOW)
            .unwrap()
            .status,
        WorkspaceStatus::Removed
    );
    assert_eq!(state.worktrees.get(&settled.id), Some(&settled));
    assert!(state.workspace_effects[&workspace.id]
        .directory_removal
        .is_none());
    assert_eq!(state.sandbox_events[&parent.id].len(), 1);
}

#[tokio::test]
async fn workspace_removal_admission_requires_a_linked_deleted_child() {
    let store = InMemorySandboxStore::default();
    let parent = sandbox();
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_removal_finality".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Ready;
    workspace.ready_at = Some(NOW.into());
    let mut child = agent("agt_historical_delete", "historical-conversation", 2);
    child.workspace_id = workspace.id.clone();
    child.status = AgentStatus::Deleted;
    child.deleted_at = Some(NOW.into());
    child.work.settle(NOW.into());
    let mut tree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: None,
        revision: 1,
    };
    {
        let mut state = store.lock();
        state.sandboxes.insert(parent.id.clone(), parent.clone());
        state
            .workspaces
            .insert(workspace.id.clone(), workspace.clone());
        state.agents.insert(child.id.clone(), child.clone());
        state.worktrees.insert(tree.id.clone(), tree.clone());
        state.agent_logs.insert(
            child.id.clone(),
            vec![AgentLogEntry {
                agent_id: child.id.clone(),
                seq: child.conversation.last_seq,
                appended_at: NOW.into(),
                kind: AgentLogKind::Deleted,
            }],
        );
    }
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
    {
        let mut state = store.lock();
        assert_eq!(state.workspaces.get(&workspace.id), Some(&workspace));
        assert!(!state.workspace_effects.contains_key(&workspace.id));
        assert!(!state.sandbox_events.contains_key(&parent.id));
        assert_eq!(state.agents.get(&child.id), Some(&child));
        assert_eq!(state.worktrees.get(&tree.id), Some(&tree));
        tree.agent_id = Some(child.id);
        state.worktrees.insert(tree.id.clone(), tree);
    }
    assert_eq!(remove().await.unwrap().status, WorkspaceStatus::Removing);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplayCase {
    OrphanWorktree,
    MissingPauseFence,
    FencingRollback,
}

#[tokio::test]
async fn workspace_removal_replay_preserves_an_admission_after_guarded_pause() {
    for case in [
        ReplayCase::OrphanWorktree,
        ReplayCase::MissingPauseFence,
        ReplayCase::FencingRollback,
    ] {
        verify_paused_removal_replay(case).await;
    }
}

async fn verify_paused_removal_replay(case: ReplayCase) {
    use crate::sandbox::lifecycle_test_support::retained_launch_home;

    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    parent.revision = 1;
    parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
    parent.lifecycle.runtime_generation_high_water = 1;
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.boot_id = Some("a".repeat(32));
    runtime.provision_generation = Some(1);
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_removal_replay".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Ready;
    workspace.ready_at = Some(NOW.into());
    let mut tree = Worktree {
        id: WorktreeId("wkt_paused_replay".into()),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: None,
        revision: 1,
    };
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let child = if case == ReplayCase::OrphanWorktree {
        None
    } else {
        let mut child = agent("agt_paused_replay", "paused-replay", 0);
        child.revision = 1;
        child.workspace_id = workspace.id.clone();
        child.worktree_id = tree.id.clone();
        child.status = AgentStatus::Stopped;
        child.stopped_at = Some(NOW.into());
        child.stop_reason = Some(crate::sandbox::AgentStopReason::Owner);
        child.conversation.conversation_id = None;
        child.conversation.runtime_generation = None;
        child.work.settle(NOW.into());
        tree.agent_id = Some(child.id.clone());
        tree.status = WorktreeStatus::Creating;
        store.create_agent(child.clone()).await.unwrap();
        Some(child)
    };
    store.create_worktree(tree.clone()).await.unwrap();
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    if case == ReplayCase::FencingRollback {
        let mut state = store.lock();
        state
            .workspace_effects
            .get_mut(&workspace.id)
            .unwrap()
            .lease
            .phase = OpExecPhase::FencingRollback;
    }
    let before = store.lock().workspace_effects[&workspace.id].clone();
    assert_eq!(
        before.agents,
        child
            .iter()
            .map(|agent| agent.id.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(before.worktrees, [tree.id.clone()]);
    assert_eq!(before.lease.op_kind, MajorOpKind::RemoveWorkspace);

    let lease = ActiveOpLease::successor(
        parent.operation_lease(),
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-worker".into(),
        workspace_timestamp_ms(NOW).unwrap(),
    )
    .unwrap();
    let mut pausing = parent.clone();
    pausing
        .begin_pause(NOW.into(), None, lease.clone())
        .unwrap();
    store
        .save_sandbox(parent.revision, pausing.clone())
        .await
        .unwrap();
    let mut paused = pausing.clone();
    paused
        .complete_lifecycle_runtime_suspension(&lease.owner_member, lease.op_fence, NOW.into())
        .unwrap();
    store
        .commit_sandbox_lifecycle(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&pausing),
            sandbox: paused.clone(),
            agents: Vec::new(),
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: NOW.into(),
            events: vec![SandboxEventKind::StatusChanged {
                from: SandboxStatus::Pausing,
                to: SandboxStatus::Paused,
            }],
        })
        .await
        .unwrap();
    assert_eq!(paused.workspace_offline_pause_fence(), Some(lease.op_fence));

    if case == ReplayCase::MissingPauseFence {
        paused.hydrate_operation_lease(None);
        let mut state = store.lock();
        state.sandboxes.insert(paused.id.clone(), paused.clone());
        assert_eq!(paused.workspace_offline_pause_fence(), None);
    }
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let child_history = child
        .as_ref()
        .map(|agent| store.lock().agent_logs.get(&agent.id).cloned());
    assert_eq!(remove().await, Ok(removing.clone()), "{case:?}");
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(removing.clone())
    );
    assert_eq!(
        store.get_worktree(&tree.id).await.unwrap(),
        Some(tree.clone())
    );
    let mut unexpected = tree;
    unexpected.id = WorktreeId("wkt_unexpected".into());
    unexpected.name = "unexpected".into();
    unexpected.path = format!("{}/.worktrees/{}", workspace.path, unexpected.name);
    unexpected.agent_id = None;
    store.create_worktree(unexpected).await.unwrap();
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict), "{case:?}");
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(removing)
    );
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    {
        let state = store.lock();
        if let Some(child) = &child {
            assert_eq!(state.agents.get(&child.id), Some(child));
            assert_eq!(
                Some(state.agent_logs.get(&child.id).cloned()),
                child_history
            );
        }
        assert_eq!(state.sandboxes.get(&paused.id), Some(&paused));
        let after = &state.workspace_effects[&workspace.id];
        assert_eq!(after.lease, before.lease);
        assert_eq!(after.originating_fence, before.originating_fence);
        assert_eq!(after.agents, before.agents);
        assert_eq!(after.worktrees, before.worktrees);
        assert!(after.target.is_none());
        assert!(after.directory_removal.is_none());
    }
    assert!(store
        .pending_workspace_removal_paths(&paused)
        .unwrap()
        .is_empty());
}

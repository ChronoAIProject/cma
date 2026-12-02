use super::*;
use crate::profiles::WorkspaceProfileRef;
use crate::sandbox::lifecycle_test_support::{agent, sandbox, NOW};
use crate::sandbox::store::workspace_worker::tests::workspace;
use crate::WorkspaceProfileId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplayCase {
    OrphanWorktree,
    MissingPauseFence,
    FencingRollback,
    Empty(OpExecPhase, Timing),
    Terminal(OpExecPhase),
    Eligible,
    ChildRefusal,
    CorruptLineage,
    MixedOrphan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timing {
    Live,
    HolderExpired,
    DeadlineElapsed,
    BothElapsed,
}

impl Timing {
    fn apply(self, lease: &mut ActiveOpLease, at_ms: i64) {
        lease.lease_until_ms = match self {
            Self::Live | Self::DeadlineElapsed => at_ms + 1_000,
            Self::HolderExpired | Self::BothElapsed => at_ms,
        };
        lease.deadline_at_ms = match self {
            Self::Live | Self::HolderExpired => at_ms + 10_000,
            Self::DeadlineElapsed | Self::BothElapsed => at_ms,
        };
    }
}

impl ReplayCase {
    fn phase(self) -> OpExecPhase {
        match self {
            Self::FencingRollback => OpExecPhase::FencingRollback,
            Self::Empty(phase, _) | Self::Terminal(phase) => phase,
            _ => OpExecPhase::Executing,
        }
    }

    fn timing(self) -> Timing {
        match self {
            Self::Empty(_, timing) => timing,
            Self::FencingRollback | Self::Terminal(_) => Timing::BothElapsed,
            _ => Timing::HolderExpired,
        }
    }

    fn has_child(self) -> bool {
        matches!(
            self,
            Self::MissingPauseFence
                | Self::FencingRollback
                | Self::Eligible
                | Self::ChildRefusal
                | Self::CorruptLineage
                | Self::MixedOrphan
        )
    }

    fn finishes(self) -> bool {
        matches!(self, Self::Empty(..) | Self::Terminal(_) | Self::Eligible)
    }
}

#[tokio::test]
async fn workspace_removal_replay_preserves_an_admission_after_guarded_pause() {
    for case in [
        ReplayCase::OrphanWorktree,
        ReplayCase::MissingPauseFence,
        ReplayCase::FencingRollback,
        ReplayCase::MixedOrphan,
    ] {
        verify_paused_removal_replay(case).await;
    }
}

#[tokio::test]
async fn workspace_removal_matrix_qualified_pause() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        for timing in [
            Timing::Live,
            Timing::HolderExpired,
            Timing::DeadlineElapsed,
            Timing::BothElapsed,
        ] {
            verify_paused_removal_replay(ReplayCase::Empty(phase, timing)).await;
        }
        verify_paused_removal_replay(ReplayCase::Terminal(phase)).await;
    }
    verify_paused_removal_replay(ReplayCase::Eligible).await;
    verify_paused_removal_replay(ReplayCase::ChildRefusal).await;
    verify_paused_removal_replay(ReplayCase::CorruptLineage).await;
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
    let child = if !case.has_child() {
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
        tree.status = if matches!(case, ReplayCase::Eligible | ReplayCase::MixedOrphan) {
            WorktreeStatus::Removed
        } else {
            WorktreeStatus::Creating
        };
        store.create_agent(child.clone()).await.unwrap();
        store
            .append_agent_log(
                &child.id,
                NOW.into(),
                AgentLogKind::Created {
                    workspace_id: workspace.id.clone(),
                    worktree_id: tree.id.clone(),
                },
            )
            .await
            .unwrap();
        Some(store.get_agent(&child.id).await.unwrap().unwrap())
    };
    if matches!(case, ReplayCase::Terminal(_)) {
        tree.status = WorktreeStatus::Removed;
    }
    let mut admitted_trees = Vec::new();
    if !matches!(case, ReplayCase::Empty(..)) {
        store.create_worktree(tree.clone()).await.unwrap();
        admitted_trees.push(tree.id.clone());
    }
    if case == ReplayCase::MixedOrphan {
        let mut orphan = tree.clone();
        orphan.id = WorktreeId("wkt_replay_orphan".into());
        orphan.name = "wt-2".into();
        orphan.path = format!("{}/.worktrees/{}", workspace.path, orphan.name);
        orphan.agent_id = None;
        orphan.status = WorktreeStatus::Ready;
        store.create_worktree(orphan.clone()).await.unwrap();
        admitted_trees.push(orphan.id);
        admitted_trees.sort();
    }
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    {
        let mut state = store.lock();
        let effect = state.workspace_effects.get_mut(&workspace.id).unwrap();
        effect.lease.phase = case.phase();
        case.timing()
            .apply(&mut effect.lease, workspace_timestamp_ms(NOW).unwrap());
    }
    let before = store.lock().workspace_effects[&workspace.id].clone();
    assert_eq!(
        before.agents,
        child
            .iter()
            .map(|agent| agent.id.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(before.worktrees, admitted_trees);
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
    if case == ReplayCase::CorruptLineage {
        let revision = tree.revision;
        tree.revision += 1;
        tree.agent_id = None;
        store.save_worktree(revision, tree.clone()).await.unwrap();
    }
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let child_history = child
        .as_ref()
        .map(|agent| store.lock().agent_logs.get(&agent.id).cloned());
    if case.finishes() {
        let removed = remove().await.unwrap();
        assert_eq!(removed.status, WorkspaceStatus::Removed, "{case:?}");
        assert_eq!(removed.revision, removing.revision + 1);
        let finished_events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        assert!(finished_events.starts_with(&events));
        assert_eq!(
            finished_events.iter().filter(|event| matches!(
                &event.kind,
                SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &workspace.id
            )).count(),
            1
        );
        let tombstones = store.pending_workspace_removal_paths(&paused).unwrap();
        assert!(tombstones
            .iter()
            .any(|entry| entry.0 == workspace.id.as_str()));
        if let Some(child) = child {
            assert_eq!(
                store.get_agent(&child.id).await.unwrap().unwrap().status,
                AgentStatus::Deleted
            );
        }
        assert_eq!(remove().await, Ok(removed));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
            finished_events
        );
        assert_eq!(
            store.pending_workspace_removal_paths(&paused).unwrap(),
            tombstones
        );
        return;
    }
    if case == ReplayCase::CorruptLineage {
        assert!(matches!(remove().await, Err(SandboxStoreError::Corrupt(_))));
    } else {
        let expected = if case == ReplayCase::ChildRefusal {
            Err(SandboxStoreError::Conflict)
        } else {
            Ok(removing.clone())
        };
        assert_eq!(remove().await, expected, "{case:?}");
    }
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
    if case == ReplayCase::CorruptLineage {
        assert!(matches!(remove().await, Err(SandboxStoreError::Corrupt(_))));
    } else {
        assert_eq!(remove().await, Err(SandboxStoreError::Conflict), "{case:?}");
    }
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

async fn admit_empty_removal(parent: &Sandbox) -> (InMemorySandboxStore, Workspace) {
    let store = InMemorySandboxStore::default();
    let workspace = workspace(
        parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_replay_matrix".into()),
            revision: 1,
        },
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let removing = store
        .begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into())
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    (store, removing)
}

#[tokio::test]
async fn workspace_removal_matrix_nonoffline_and_absent_parent() {
    let mut parent = sandbox();
    parent.revision = 1;
    let (store, removing) = admit_empty_removal(&parent).await;
    let foreign = SubjectId("foreign-owner".into());
    let remove = || store.begin_workspace_removal(&removing.id, &removing.owner, NOW.into());
    let mut corrupt = agent("agt_uncorrelated", "corrupt-lineage", 0);
    corrupt.workspace_id = removing.id.clone();
    corrupt.owner = foreign.clone();
    store
        .lock()
        .agents
        .insert(corrupt.id.clone(), corrupt.clone());
    for status in [
        Some(SandboxStatus::Active),
        Some(SandboxStatus::Failed),
        Some(SandboxStatus::Provisioning),
        Some(SandboxStatus::Pausing),
        Some(SandboxStatus::Reviving),
        Some(SandboxStatus::Rotating),
        Some(SandboxStatus::Retiring),
        None,
    ] {
        {
            let mut state = store.lock();
            if let Some(status) = status {
                parent.status = status;
                state.sandboxes.insert(parent.id.clone(), parent.clone());
            } else {
                state.sandboxes.remove(&parent.id);
            }
        }
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            let before = {
                let mut state = store.lock();
                let effect = state.workspace_effects.get_mut(&removing.id).unwrap();
                effect.lease.phase = phase;
                effect.lease.clone()
            };
            assert_eq!(remove().await, Ok(removing.clone()), "{status:?} {phase:?}");
            assert_eq!(
                store
                    .begin_workspace_removal(&removing.id, &foreign, NOW.into())
                    .await,
                Err(SandboxStoreError::NotFound)
            );
            let state = store.lock();
            let after = &state.workspace_effects[&removing.id];
            assert_eq!(after.lease, before);
            assert!(after.agents.is_empty());
            assert!(after.worktrees.is_empty());
            assert!(after.target.is_none());
            assert!(after.directory_removal.is_none());
            assert_eq!(state.agents.get(&corrupt.id), Some(&corrupt));
            assert_eq!(state.workspaces.get(&removing.id), Some(&removing));
            assert!(state.sandbox_events.get(&parent.id).is_none());
        }
    }
}

#[tokio::test]
async fn workspace_removal_matrix_retired_and_removed() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let mut parent = sandbox();
        parent.revision = 1;
        let (store, removing) = admit_empty_removal(&parent).await;
        let remove = || store.begin_workspace_removal(&removing.id, &removing.owner, NOW.into());
        parent.status = SandboxStatus::Retired;
        parent.retired_at = Some(NOW.into());
        {
            let mut state = store.lock();
            state.sandboxes.insert(parent.id.clone(), parent.clone());
            state
                .workspace_effects
                .get_mut(&removing.id)
                .unwrap()
                .lease
                .phase = phase;
        }
        assert_eq!(remove().await, Err(SandboxStoreError::SandboxNotReady));
        assert_eq!(
            store.get_workspace(&removing.id).await.unwrap(),
            Some(removing.clone())
        );
        assert!(store
            .sandbox_events(&parent.id, 0, 20)
            .await
            .unwrap()
            .is_empty());

        parent.runtime = None;
        store
            .lock()
            .sandboxes
            .insert(parent.id.clone(), parent.clone());
        let removed = remove().await.unwrap();
        assert_eq!(removed.status, WorkspaceStatus::Removed);
        assert_eq!(removed.revision, removing.revision + 1);
        let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            SandboxEventKind::WorkspaceRemoved {
                workspace_id: removing.id.clone(),
            }
        );
        assert!(store.lock().workspace_effects[&removing.id]
            .directory_removal
            .is_none());
        assert_eq!(remove().await, Ok(removed.clone()));
        store.lock().sandboxes.remove(&parent.id);
        assert_eq!(remove().await, Ok(removed));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
            events
        );
    }
}

use super::*;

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
        .domain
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
                state.domain.sandboxes.insert(parent.id.clone(), parent.clone());
            } else {
                state.domain.sandboxes.remove(&parent.id);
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
            assert_eq!(state.domain.agents.get(&corrupt.id), Some(&corrupt));
            assert_eq!(state.domain.workspaces.get(&removing.id), Some(&removing));
            assert!(!state.domain.sandbox_events.contains_key(&parent.id));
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
            state.domain.sandboxes.insert(parent.id.clone(), parent.clone());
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
            .domain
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
        let mut corrupt = agent("agt_removed_corrupt", "foreign-conversation", 0);
        corrupt.workspace_id = removing.id.clone();
        corrupt.owner = SubjectId("foreign-owner".into());
        store
            .lock()
            .domain
            .agents
            .insert(corrupt.id.clone(), corrupt.clone());
        for status in [
            SandboxStatus::Active,
            SandboxStatus::Failed,
            SandboxStatus::Provisioning,
            SandboxStatus::Pausing,
            SandboxStatus::Paused,
            SandboxStatus::Reviving,
            SandboxStatus::Rotating,
            SandboxStatus::Retiring,
            SandboxStatus::Retired,
        ] {
            parent.status = status;
            store
                .lock()
                .domain
                .sandboxes
                .insert(parent.id.clone(), parent.clone());
            assert_eq!(remove().await, Ok(removed.clone()), "{status:?}");
        }
        store.lock().domain.sandboxes.remove(&parent.id);
        assert_eq!(remove().await, Ok(removed.clone()));
        assert_eq!(
            store.get_workspace(&removing.id).await.unwrap(),
            Some(removed)
        );
        assert_eq!(store.lock().domain.agents.get(&corrupt.id), Some(&corrupt));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
            events
        );
    }
}

#[derive(Clone, Copy, Debug)]
enum RetiredVictim {
    Empty,
    Terminal,
    Eligible,
    ChildRefusal,
    Orphan,
    MissingVictim,
    UnprovedDelete,
    CorruptLineage,
}

const RETIRED_VICTIMS: [RetiredVictim; 8] = [
    RetiredVictim::Empty,
    RetiredVictim::Terminal,
    RetiredVictim::Eligible,
    RetiredVictim::ChildRefusal,
    RetiredVictim::Orphan,
    RetiredVictim::MissingVictim,
    RetiredVictim::UnprovedDelete,
    RetiredVictim::CorruptLineage,
];

#[tokio::test]
async fn workspace_removal_matrix_proved_retired() {
    verify_retired_victims(true).await;
}

#[tokio::test]
async fn workspace_removal_matrix_unproved_retired() {
    verify_retired_victims(false).await;
}

async fn verify_retired_victims(proved: bool) {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        for (index, victim) in RETIRED_VICTIMS.into_iter().enumerate() {
            let timing = [
                Timing::Live,
                Timing::HolderExpired,
                Timing::DeadlineElapsed,
                Timing::BothElapsed,
            ][index % 4];
            verify_retired_victim(proved, victim, phase, timing).await;
        }
    }
}

async fn verify_retired_victim(
    proved: bool,
    victim: RetiredVictim,
    phase: OpExecPhase,
    timing: Timing,
) {
    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    parent.revision = 1;
    let mut workspace = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_retired_matrix".into()),
            revision: 1,
        },
    );
    workspace.status = WorkspaceStatus::Ready;
    workspace.ready_at = Some(NOW.into());
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();

    let mut child = agent("agt_retired_victim", "historical-conversation", 1);
    child.workspace_id = workspace.id.clone();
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
        agent_id: Some(child.id.clone()),
        revision: 1,
    };
    let mut sibling = tree.clone();
    sibling.id = WorktreeId("wkt_retired_sibling".into());
    sibling.name = "wt-2".into();
    sibling.path = format!("{}/.worktrees/wt-2", workspace.path);
    sibling.agent_id = None;
    {
        let mut state = store.lock();
        match victim {
            RetiredVictim::Empty => {}
            RetiredVictim::Orphan => {
                tree.status = WorktreeStatus::Ready;
                tree.agent_id = None;
            }
            RetiredVictim::Eligible
            | RetiredVictim::ChildRefusal
            | RetiredVictim::CorruptLineage => {
                child.status = AgentStatus::Stopped;
                child.stopped_at = Some(NOW.into());
                child.stop_reason = Some(crate::sandbox::AgentStopReason::Owner);
                if matches!(victim, RetiredVictim::Eligible) {
                    child.origin = crate::sandbox::AgentOrigin::Lifecycle {
                        operation_id: "retired-child-admission".into(),
                    };
                    child.ready_at = None;
                    child.conversation.conversation_id = None;
                    child.conversation.runtime_generation = None;
                    child.conversation.last_seq = 0;
                    assert!(child.has_no_runtime_effects());
                }
                state.domain.agents.insert(child.id.clone(), child.clone());
            }
            _ => {
                child.status = AgentStatus::Deleted;
                child.deleted_at = Some(NOW.into());
                child.work.settle(NOW.into());
                state.domain.agents.insert(child.id.clone(), child.clone());
                state.domain.agent_logs.insert(
                    child.id.clone(),
                    vec![AgentLogEntry {
                        agent_id: child.id.clone(),
                        seq: 1,
                        appended_at: NOW.into(),
                        kind: AgentLogKind::Deleted,
                    }],
                );
            }
        }
        if !matches!(victim, RetiredVictim::Empty) {
            state.domain.worktrees.insert(tree.id.clone(), tree.clone());
        }
        if matches!(victim, RetiredVictim::MissingVictim) {
            state
                .domain
                .worktrees
                .insert(sibling.id.clone(), sibling.clone());
        }
    }
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    parent.status = SandboxStatus::Retired;
    parent.retired_at = Some(NOW.into());
    if proved {
        parent.runtime = None;
    }
    let (before, agents, worktrees, history) = {
        let mut state = store.lock();
        assert_eq!(offline_parent(&parent), proved);
        state.domain.sandboxes.insert(parent.id.clone(), parent.clone());
        let admitted = workspace_victims(&state, &workspace);
        let effect = state.workspace_effects.get_mut(&workspace.id).unwrap();
        assert_eq!((effect.agents.clone(), effect.worktrees.clone()), admitted);
        effect.lease.phase = phase;
        timing.apply(&mut effect.lease, workspace_timestamp_ms(NOW).unwrap());
        let before = effect.clone();
        match victim {
            RetiredVictim::MissingVictim => {
                state.domain.worktrees.remove(&sibling.id).unwrap();
            }
            RetiredVictim::UnprovedDelete => {
                state.domain.agent_logs.remove(&child.id).unwrap();
            }
            RetiredVictim::CorruptLineage => {
                state.domain.worktrees.get_mut(&tree.id).unwrap().agent_id = None;
            }
            _ => {}
        }
        (
            before,
            state.domain.agents.clone(),
            state.domain.worktrees.clone(),
            state.domain.agent_logs.clone(),
        )
    };

    let result = remove().await;
    let label = format!("{proved} {victim:?} {phase:?} {timing:?}");
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    match victim {
        RetiredVictim::Empty | RetiredVictim::Terminal if proved => {
            let removed = result.unwrap_or_else(|error| panic!("{label}: {error}"));
            assert_eq!(removed.status, WorkspaceStatus::Removed, "{label}");
            assert_eq!(removed.revision, removing.revision + 1, "{label}");
            assert_eq!(removed.id, removing.id);
            assert_eq!(removed.name, removing.name);
            assert_eq!(events.len(), 1);
            assert_eq!(
                events[0].kind,
                SandboxEventKind::WorkspaceRemoved {
                    workspace_id: workspace.id.clone()
                }
            );
            assert_eq!(remove().await, Ok(removed.clone()));
            assert_eq!(
                store.get_workspace(&workspace.id).await.unwrap(),
                Some(removed)
            );
        }
        _ => {
            match victim {
                RetiredVictim::MissingVictim | RetiredVictim::UnprovedDelete => {
                    assert_eq!(result, Err(SandboxStoreError::Conflict), "{label}");
                }
                RetiredVictim::CorruptLineage => {
                    assert!(
                        matches!(result, Err(SandboxStoreError::Corrupt(_))),
                        "{label}: {result:?}"
                    );
                }
                _ => assert_eq!(result, Err(SandboxStoreError::SandboxNotReady), "{label}"),
            }
            assert_eq!(
                store.get_workspace(&workspace.id).await.unwrap(),
                Some(removing)
            );
            assert!(events.is_empty());
        }
    }
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    let state = store.lock();
    let effect = &state.workspace_effects[&workspace.id];
    assert_eq!(effect.lease, before.lease);
    assert_eq!(effect.originating_fence, before.originating_fence);
    assert_eq!(effect.agents, before.agents);
    assert_eq!(effect.worktrees, before.worktrees);
    assert!(effect.target == before.target);
    assert!(effect.directory_removal.is_none());
    assert_eq!(state.domain.agents, agents);
    assert_eq!(state.domain.worktrees, worktrees);
    assert_eq!(state.domain.agent_logs, history);
    assert_eq!(state.domain.sandboxes.get(&parent.id), Some(&parent));
}

#[tokio::test]
async fn workspace_removal_matrix_older_admission_refuses_missing_effect_and_invalid_kind() {
    let mut parent = sandbox();
    parent.revision = 1;
    let (store, removing) = admit_empty_removal(&parent).await;
    parent.status = SandboxStatus::Retired;
    parent.runtime = None;
    parent.retired_at = Some(NOW.into());
    let admitted = {
        let mut state = store.lock();
        state.domain.sandboxes.insert(parent.id.clone(), parent.clone());
        state.workspace_effects.remove(&removing.id).unwrap()
    };
    let remove = || store.begin_workspace_removal(&removing.id, &removing.owner, NOW.into());
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
    assert!(!store.lock().workspace_effects.contains_key(&removing.id));
    let mut invalid = admitted;
    invalid.lease.op_kind = MajorOpKind::CreateWorkspace;
    store
        .lock()
        .workspace_effects
        .insert(removing.id.clone(), invalid.clone());
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
    assert_eq!(
        store.get_workspace(&removing.id).await.unwrap(),
        Some(removing.clone())
    );
    let after = store.lock().workspace_effects[&removing.id].clone();
    assert_eq!(after.lease, invalid.lease);
    assert_eq!(after.agents, invalid.agents);
    assert_eq!(after.worktrees, invalid.worktrees);
    assert!(after.target == invalid.target);
    assert!(after.directory_removal.is_none());
    assert!(store
        .sandbox_events(&parent.id, 0, 20)
        .await
        .unwrap()
        .is_empty());
}

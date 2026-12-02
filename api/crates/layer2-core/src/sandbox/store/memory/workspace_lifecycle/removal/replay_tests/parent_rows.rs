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

use super::*;

#[tokio::test]
async fn active_workspace_removal_worker_rejects_child_delete_drift() {
    for linked in [true, false] {
        verify_unpublished_child_delete_is_refused(linked).await;
    }
}

async fn verify_unpublished_child_delete_is_refused(linked: bool) {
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

    let workspace = store
        .begin_workspace_removal(&genuine.workspace_id, &genuine.owner, at.clone())
        .await
        .unwrap();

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
    if !linked {
        tree.agent_id = None;
    }
    tree.revision += 1;
    store
        .save_worktree(tree.revision - 1, tree.clone())
        .await
        .unwrap();

    let events = store
        .sandbox_events(&workspace.sandbox_id, 0, 100)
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
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
        events
    );
    assert!(requests.lock().unwrap().is_empty());
}

use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_nonoffline_and_absent_parent() {
    let (client, name) = database("workspace_nonoffline_admission_replay").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_replay_nonoffline");
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(&parent, "wks_atomic", "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let workspace_filter = doc! {"_id": workspace.id.as_str()};
    let parent_filter = doc! {"_id": parent.id.as_str()};
    let corrupt = doc! {"_id": "agt_corrupt", "workspace_id": workspace.id.as_str()};
    store.agents.insert_one(corrupt.clone()).await.unwrap();
    let foreign = layer2_core::SubjectId("foreign-owner".into());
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
        if let Some(status) = status {
            store
                .sandboxes
                .update_one(
                    parent_filter.clone(),
                    doc! {"$set": {"status": status.as_str()}},
                )
                .await
                .unwrap();
        } else {
            store
                .sandboxes
                .delete_one(parent_filter.clone())
                .await
                .unwrap();
        }
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            store
                .workspaces
                .update_one(
                    workspace_filter.clone(),
                    doc! {"$set": {
                        "op_lease.phase": mongodb::bson::serialize_to_bson(&phase).unwrap()
                    }},
                )
                .await
                .unwrap();
            let before = store
                .workspaces
                .find_one(workspace_filter.clone())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(remove().await, Ok(removing.clone()), "{status:?} {phase:?}");
            assert_eq!(
                store
                    .begin_workspace_removal(&workspace.id, &foreign, NOW.into())
                    .await,
                Err(SandboxStoreError::NotFound)
            );
            assert_eq!(
                store
                    .workspaces
                    .find_one(workspace_filter.clone())
                    .await
                    .unwrap(),
                Some(before)
            );
            assert_eq!(
                store
                    .agents
                    .find_one(doc! {"_id": "agt_corrupt"})
                    .await
                    .unwrap(),
                Some(corrupt.clone())
            );
            assert!(store
                .sandbox_events(&parent.id, 0, 20)
                .await
                .unwrap()
                .is_empty());
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_retired_and_removed() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let (client, name) = database("workspace_retired_admission_replay").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let mut parent = sandbox("sbx_replay_retired");
        parent.runtime = Some(RuntimeBinding {
            boot_id: None,
            runtime_id: "fixture-runtime".into(),
            runtime_version: "fixture-image".into(),
            provision_generation: None,
            bound_at: NOW.into(),
        });
        store.create_sandbox(parent.clone()).await.unwrap();
        let workspace = ready_workspace(&parent, "wks_atomic", "project");
        store.create_workspace(workspace.clone()).await.unwrap();
        let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
        let removing = remove().await.unwrap();
        assert_eq!(removing.status, WorkspaceStatus::Removing);
        let workspace_filter = doc! {"_id": workspace.id.as_str()};
        let parent_filter = doc! {"_id": parent.id.as_str()};
        store
            .workspaces
            .update_one(
                workspace_filter.clone(),
                doc! {"$set": {
                    "op_lease.phase": mongodb::bson::serialize_to_bson(&phase).unwrap()
                }},
            )
            .await
            .unwrap();
        parent.status = SandboxStatus::Retired;
        parent.retired_at = Some(NOW.into());
        let fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
        store
            .sandboxes
            .update_one(parent_filter.clone(), doc! {"$set": fields})
            .await
            .unwrap();
        let before = store
            .workspaces
            .find_one(workspace_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(remove().await, Err(SandboxStoreError::SandboxNotReady));
        assert_eq!(
            store
                .workspaces
                .find_one(workspace_filter.clone())
                .await
                .unwrap(),
            Some(before)
        );
        assert!(store
            .sandbox_events(&parent.id, 0, 20)
            .await
            .unwrap()
            .is_empty());

        parent.runtime = None;
        let fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
        store
            .sandboxes
            .update_one(parent_filter.clone(), doc! {"$set": fields})
            .await
            .unwrap();
        let removed = remove().await.unwrap();
        assert_eq!(removed.status, WorkspaceStatus::Removed);
        assert_eq!(removed.revision, removing.revision + 1);
        let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            SandboxEventKind::WorkspaceRemoved {
                workspace_id: workspace.id.clone(),
            }
        );
        assert!(!store
            .sandboxes
            .find_one(parent_filter.clone())
            .await
            .unwrap()
            .unwrap()
            .contains_key("pending_dir_tombstones"));
        let terminal = store
            .workspaces
            .find_one(workspace_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(remove().await, Ok(removed.clone()));
        let event_filter = doc! {"sandbox_id": parent.id.as_str()};
        let persisted_event = store
            .sandbox_events
            .find_one(event_filter.clone())
            .await
            .unwrap()
            .unwrap();
        store.sandboxes.delete_one(parent_filter).await.unwrap();
        assert_eq!(remove().await, Ok(removed));
        assert_eq!(
            store.workspaces.find_one(workspace_filter).await.unwrap(),
            Some(terminal)
        );
        assert_eq!(
            store
                .sandbox_events
                .count_documents(event_filter.clone())
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store.sandbox_events.find_one(event_filter).await.unwrap(),
            Some(persisted_event)
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_workspace_removal_matrix_older_admission() {
    let (client, name) = database("workspace_older_admission_replay").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = sandbox("sbx_older_workspace_removal");
    store.create_sandbox(parent.clone()).await.unwrap();
    let workspace = ready_workspace(&parent, "wks_atomic", "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    let remove = || store.begin_workspace_removal(&workspace.id, &workspace.owner, NOW.into());
    let removing = remove().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let filter = doc! {"_id": workspace.id.as_str()};
    parent.status = SandboxStatus::Retired;
    parent.retired_at = Some(NOW.into());
    let fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
    store
        .sandboxes
        .update_one(doc! {"_id": parent.id.as_str()}, doc! {"$set": fields})
        .await
        .unwrap();
    store
        .workspaces
        .update_one(filter.clone(), doc! {"$unset": {"op_lease": ""}})
        .await
        .unwrap();
    let before = store
        .workspaces
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(remove().await, Ok(removing));
    assert_eq!(
        store.workspaces.find_one(filter.clone()).await.unwrap(),
        Some(before)
    );
    store
        .workspaces
        .update_one(
            filter.clone(),
            doc! {"$unset": {"workspace_removal_victims": ""}},
        )
        .await
        .unwrap();
    let malformed = store
        .workspaces
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(remove().await, Err(SandboxStoreError::Conflict));
    assert_eq!(
        store.workspaces.find_one(filter).await.unwrap(),
        Some(malformed)
    );
    assert!(store
        .sandbox_events(&parent.id, 0, 20)
        .await
        .unwrap()
        .is_empty());
    client.database(&name).drop().await.unwrap();
}

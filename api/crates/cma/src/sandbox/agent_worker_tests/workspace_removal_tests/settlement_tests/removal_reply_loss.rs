use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_removal_replays_a_lost_reply_after_the_deadline() {
    use mongodb::bson::{doc, Document};

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let workspace = &harness.workspace;
    let sandboxes = fixture.database.collection::<Document>("sandboxes");
    let workspaces = fixture.database.collection::<Document>("workspaces");
    let sandbox_id = workspace.sandbox_id.as_str();
    let matched = sandboxes
        .update_one(
            doc! {"_id": sandbox_id},
            doc! {"$set": {"shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox_id))}},
        )
        .await
        .unwrap();
    assert_eq!(matched.matched_count, 1);
    let dependencies = || WorkspaceWorkerDependencies {
        store: harness.store.clone(),
        adapter: harness.adapter.clone(),
    };
    let mut config = WorkspaceWorkerConfig::new("workspace-original", DEPLOYMENT_ID);
    config.retry_delay = Duration::ZERO;
    let removals = Arc::new(Mutex::new(Vec::new()));
    let worker = WorkspaceWorker::new_recording_removals_with_reply_loss(
        dependencies(),
        config.clone(),
        removals.clone(),
        true,
    );
    let now = SystemTime::now();
    let removing = harness
        .store
        .begin_workspace_removal(&workspace.id, &workspace.owner, rfc3339_at(now))
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    assert!(harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .workspaces
        .contains_key(&workspace.name));
    assert!(worker.run_one(&workspace.id, now).await.unwrap());

    let filter = doc! {"_id": workspace.id.as_str()};
    let pinned = workspaces.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(pinned.get_str("status").unwrap(), "removing");
    let target = pinned.get_document("workspace_effect_target").unwrap();
    assert_eq!(removals.lock().unwrap().len(), 1);
    assert!(!harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .workspaces
        .contains_key(&workspace.name));

    let expiry = workspaces
        .update_one(
            filter.clone(),
            doc! {"$set": {
                "op_lease.lease_until_ms": 1_i64,
                "op_lease.deadline_at_ms": 1_i64,
                "workspace_operation_claim.deadline_at_ms": 1_i64,
            }},
        )
        .await
        .unwrap();
    assert_eq!(expiry.matched_count, 1);
    config.holder = "workspace-replacement".into();
    let replacement =
        WorkspaceWorker::new_recording_removals(dependencies(), config, removals.clone());
    super::super::settlement_fixture::run_next_removal_pass(&replacement, &workspace.id)
        .await
        .unwrap();
    let fencing = workspaces.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(fencing.get_str("status").unwrap(), "removing");
    assert_eq!(
        fencing
            .get_document("op_lease")
            .unwrap()
            .get_str("phase")
            .unwrap(),
        "fencing_rollback"
    );
    assert_eq!(
        fencing.get_document("workspace_effect_target").unwrap(),
        target
    );
    assert_eq!(removals.lock().unwrap().len(), 1);
    super::super::settlement_fixture::run_next_removal_pass(&replacement, &workspace.id)
        .await
        .unwrap();
    let removed = workspaces.find_one(filter).await.unwrap().unwrap();
    assert_eq!(removed.get_str("status").unwrap(), "removed");
    assert_eq!(
        removed.get_document("workspace_effect_target").unwrap(),
        target
    );
    {
        let requests = removals.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].request, requests[1].request);
        assert_eq!(requests[0].provenance, requests[1].provenance);
        assert!(requests[1].authority_fence > requests[0].authority_fence);
    }
    assert!(!harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .workspaces
        .contains_key(&workspace.name));
    assert!(!worker
        .run_one(&workspace.id, SystemTime::now())
        .await
        .unwrap());
    assert_eq!(removals.lock().unwrap().len(), 2);
    let events = harness
        .store
        .sandbox_events(&workspace.sandbox_id, 0, 100)
        .await
        .unwrap();
    assert_eq!(events.iter().filter(|event| matches!(&event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &workspace.id)).count(), 1);
    fixture.database.drop().await.unwrap();
}

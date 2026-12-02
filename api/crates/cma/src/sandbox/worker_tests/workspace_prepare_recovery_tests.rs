use super::harness::fenced_mongo::{Fixture, LeaseTiming};
use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::WorkspaceStore;
use layer2_core::sandbox::{
    CreateInlineWorkspace, InlineWorkspaceSource, ProvisioningExecution, TypedFailure,
    WorkspaceService, WorkspaceServiceError, WorkspaceStatus,
};
use mongodb::bson::{self, doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_prepare_recovery_replays_only_the_original_actor_and_key() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let mongo = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
    let store = Arc::new(mongo.store.clone());
    let parent = crate::store::MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    assert_eq!(parent.status, SandboxStatus::Active);

    let owner = caller(parent.owner.as_str(), [Capability::UseOwnSandboxes]);
    let operator = caller("operator", [Capability::ControlAnySandbox]);
    let foreign = caller("foreign", [Capability::UseOwnSandboxes]);
    let service = WorkspaceService::new(store.clone(), Arc::new(InMemoryProfileStore::default()));
    let mut failed = service
        .create_inline(
            &owner,
            &parent.id,
            CreateInlineWorkspace {
                source: InlineWorkspaceSource::Empty,
                name: Some("original".into()),
            },
        )
        .await
        .unwrap();
    let revision = failed.revision;
    let at = rfc3339_at(SystemTime::now());
    failed.work.execution = Some(ProvisioningExecution::default());
    failed.work.reset_schedule(at.clone());
    failed
        .transition(
            WorkspaceStatus::Failed,
            at,
            Some(TypedFailure {
                class: "workspace_prepare_outcome_unknown".into(),
                detail: "original prepare failed".into(),
            }),
        )
        .unwrap();
    store
        .save_workspace(revision, failed.clone())
        .await
        .unwrap();
    // The historical failure predates numbered Workspace preparation.
    let rows = mongo
        .client
        .database(&mongo.rows.namespace().db)
        .collection::<Document>("workspaces");
    let filter = doc! {"_id": failed.id.as_str()};
    let historical = rows
        .update_one(filter.clone(), doc! {"$unset": {"op_lease": ""}})
        .await
        .unwrap();
    assert_eq!(historical.modified_count, 1);
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();

    let requests = harness.backend.requests().await;
    assert_eq!(
        service.recover_prepare(&owner, &failed.id, "unknown").await,
        Err(WorkspaceServiceError::RecoveryConflict),
    );
    assert_eq!(
        store.get_workspace(&failed.id).await.unwrap(),
        Some(failed.clone())
    );
    assert_eq!(harness.backend.requests().await, requests);

    // Exercise the confirmed historical failure accepted by the REST contract.
    let revision = failed.revision;
    failed.revision += 1;
    failed.failed = Some(TypedFailure {
        class: "prepare_failed".into(),
        detail: "terminal".into(),
    });
    store
        .save_workspace(revision, failed.clone())
        .await
        .unwrap();
    let recovered = service
        .recover_prepare(&owner, &failed.id, "first")
        .await
        .unwrap();
    assert_eq!(recovered.status, WorkspaceStatus::Preparing);
    assert_eq!(recovered.revision, failed.revision + 1);
    let admitted = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let lease: ActiveOpLease =
        bson::deserialize_from_document(admitted.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::CreateWorkspace);
    assert_eq!(lease.op_id, "first");
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.originating_fence(), 1);
    assert_eq!(
        store.get_workspace(&failed.id).await.unwrap(),
        Some(recovered.clone())
    );
    for _ in 0..2 {
        assert_eq!(
            service
                .recover_prepare(&owner, &recovered.id, "first")
                .await
                .unwrap(),
            recovered
        );
    }
    for (actor, key) in [(&owner, "second"), (&operator, "first")] {
        assert!(matches!(
            service.recover_prepare(actor, &recovered.id, key).await,
            Err(WorkspaceServiceError::RecoveryConflict)
        ));
    }
    assert!(matches!(
        service
            .recover_prepare(&foreign, &recovered.id, "first")
            .await,
        Err(WorkspaceServiceError::NotFound)
    ));
    assert_eq!(
        store.get_workspace(&recovered.id).await.unwrap(),
        Some(recovered)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap(),
        parent
    );
    assert_eq!(rows.find_one(filter).await.unwrap(), Some(admitted));
    assert_eq!(harness.backend.requests().await, requests);
    mongo.drop_database().await;
}

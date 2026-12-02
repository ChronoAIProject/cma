use super::workspace_paused_removal_tests::Fixture;
use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::WorkspaceStore;
use layer2_core::sandbox::{
    ProvisioningExecution, TypedFailure, WorkspaceServiceError, WorkspaceStatus,
};
use layer3_adapter::hosted::HostedMutation;
use mongodb::bson::{self, doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_prepare_recovery_replays_only_the_original_actor_and_key() {
    let f = Fixture::new(true).await;
    let store = &f.store;
    let service = &f.service;
    let owner = &f.owner;
    let operator = caller("operator", [Capability::ControlAnySandbox]);
    let foreign = caller("foreign", [Capability::UseOwnSandboxes]);
    f.backend.record_workspace_recovery_requests();
    let worker = f.worker("prepare-recovery");
    let mut failed = f.create("original").await.unwrap();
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
    let rows = f
        .mongo
        .client
        .database(&f.mongo.rows.namespace().db)
        .collection::<Document>("workspaces");
    let filter = doc! {"_id": failed.id.as_str()};
    let historical = rows
        .update_one(filter.clone(), doc! {"$unset": {"op_lease": ""}})
        .await
        .unwrap();
    assert_eq!(historical.modified_count, 1);
    let parent = f.parent().await;
    assert_eq!(parent.status, SandboxStatus::Active);

    let requests = f.backend.requests().await;
    assert!(f.backend.workspace_recovery_requests().is_empty());
    assert_eq!(
        service.recover_prepare(owner, &failed.id, "unknown").await,
        Err(WorkspaceServiceError::RecoveryConflict),
    );
    assert_eq!(
        store.get_workspace(&failed.id).await.unwrap(),
        Some(failed.clone())
    );
    assert!(!worker.run_one(&failed.id, SystemTime::now()).await.unwrap());
    assert_eq!(f.backend.requests().await, requests);
    assert!(f.backend.workspace_recovery_requests().is_empty());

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
        .recover_prepare(owner, &failed.id, "first")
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
                .recover_prepare(owner, &recovered.id, "first")
                .await
                .unwrap(),
            recovered
        );
    }
    for (actor, key) in [(owner, "second"), (&operator, "first")] {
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
        Some(recovered.clone())
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap(),
        parent
    );
    assert_eq!(rows.find_one(filter).await.unwrap(), Some(admitted));
    assert_eq!(f.backend.requests().await, requests);
    assert!(f.backend.workspace_recovery_requests().is_empty());

    let ready = worker
        .run_until_ready(&recovered.id, SystemTime::now())
        .await
        .unwrap()
        .workspace;
    assert_eq!(ready.id, recovered.id);
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert!(ready.work_is_settled());
    let observed = f.backend.workspace_recovery_requests();
    let [(handle, HostedMutation::InitializeWorkspace(request))] = observed.as_slice() else {
        panic!("expected exactly one Workspace initialization");
    };
    assert_eq!(handle.0, parent.runtime.as_ref().unwrap().runtime_id);
    assert_eq!(
        request.request.workspace.workspace_id,
        recovered.id.as_str()
    );
    assert_eq!(request.request.workspace.name, recovered.name);
    let provenance = request.provenance.as_ref().unwrap();
    assert_eq!(provenance.originating_fence, lease.originating_fence());
    assert_eq!(provenance.runtime.sandbox_id, parent.id.as_str());
    f.mongo.drop_database().await;
}

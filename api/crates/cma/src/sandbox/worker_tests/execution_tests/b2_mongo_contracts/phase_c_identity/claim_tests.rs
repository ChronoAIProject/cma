use super::*;
use crate::sandbox::worker::fenced_timeout::{RollbackCause, TimeoutPersistence};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::WorkspaceWorkerStore;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_publication_reclaims_an_expired_undispatched_workspace() {
    exercise(Occupancy::ExpiredClaim).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_rollback_reclaims_only_the_undispatched_workspace_after_multiple_claims() {
    exercise(Occupancy::ExpiredClaimRollback).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_rollback_settles_a_retried_workspace_only_under_its_expired_rollback_fence() {
    exercise(Occupancy::RetriedClaimRollback).await;
}

pub(super) async fn retry_rollback(database: &mongodb::Database, workspace: &Workspace) {
    // A retry released the work lease, retaining its operation and execution settings.
    let result = database.collection::<Document>("workspaces").update_one(
        doc! {"_id": workspace.id.as_str()},
        doc! {
            "$unset": {"record.work.lease": ""},
            "$set": {
                "work_lease_expires_at": mongodb::bson::Bson::Null,
                "record.work.attempts": 2_i64,
                "record.work.execution": mongodb::bson::serialize_to_document(&custom_execution()).unwrap(),
                "op_lease.phase": "fencing_rollback",
                "workspace_operation_claim.phase": "fencing_rollback",
            },
        },
    ).await.unwrap();
    assert_eq!(result.modified_count, 1);
}

pub(super) async fn claim(store: &MongoSandboxStore, workspace: &Workspace) -> Option<Workspace> {
    let now = std::time::SystemTime::now();
    store
        .claim_workspace_work(
            &workspace.id,
            "workspace-successor",
            layer2_core::rfc3339_at(now),
            layer2_core::rfc3339_at(now + Duration::from_secs(15)),
        )
        .await
        .unwrap()
}

pub(super) async fn historical_claim(
    store: &MongoSandboxStore,
    database: &mongodb::Database,
    workspace: &Workspace,
    twice: bool,
) {
    assert!(claim(store, workspace).await.is_none());
    // Reproduce the old acquisition with the real Mongo worker. Prior
    // workers missed the pin once the parent left Executing.
    let rows = database.collection::<Document>("sandboxes");
    let filter = doc! {"_id": workspace.sandbox_id.as_str()};
    let saved = rows.find_one(filter.clone()).await.unwrap().unwrap();
    rows.update_one(
        filter.clone(),
        doc! {"$set":{"op_lease.phase":"fencing_rollback"}, "$unset":{"op_create_workspace":""}},
    )
    .await
    .unwrap();
    let children = database.collection::<Document>("workspaces");
    for fence in 1..=if twice { 2 } else { 1 } {
        let claimed = claim(store, workspace).await.unwrap();
        assert_eq!(claimed.work.last_fence(), Some(fence));
        assert_eq!(claimed.operation_lease().unwrap().op_fence, fence + 1);
        let expired = store.outbox_debts().server_time_ms().await.unwrap() - 1;
        let at =
            layer2_core::rfc3339_at(mongodb::bson::DateTime::from_millis(expired).to_system_time());
        children
            .update_one(
                doc! {"_id":workspace.id.as_str()},
                doc! {"$set":{
                    "op_lease.lease_until_ms":expired,
                    "record.work.lease.expires_at": &at,
                    "work_lease_expires_at": &at,
                }},
            )
            .await
            .unwrap();
    }
    rows.replace_one(filter, saved).await.unwrap();
}

pub(super) async fn rollback(
    store: &MongoSandboxStore,
    database: &mongodb::Database,
    harness: &Harness,
    ctx: &OperationContext,
    workspace: &Workspace,
) {
    let cause = RollbackCause::EffectRefused;
    let phases = store.sandbox_phases("provisioning");
    assert_eq!(
        phases
            .mark_fencing_rollback(ctx, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    let mut ctx = ctx.clone();
    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(claim(store, workspace).await.is_none());
    let worker = &harness.worker;
    let proof = worker
        .fence_create_allocation(store, &ctx)
        .await
        .unwrap()
        .unwrap();
    let (proof, receipt) = worker
        .capture_create_rollback(store, &ctx, proof)
        .await
        .unwrap()
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let rows = database.collection::<Document>("workspaces");
    let filter = doc! {"_id":workspace.id.as_str()};
    let original = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let mut changes = vec![
        doc! {"op_lease.lease_until_ms":i64::MAX},
        doc! {"workspace_operation_claim.owner_member":"foreign"},
        doc! {"workspace_operation_claim.work_fence":1_i64},
        doc! {"workspace_operation_claim.op_fence":1_i64},
        doc! {"op_lease.op_id":"foreign", "workspace_operation_claim.op_id":"foreign"},
        doc! {"workspace_effect_target":{}},
        doc! {"owned_workspace_cleanup_admission_v1":{}},
    ];
    if original
        .get_document("op_lease")
        .unwrap()
        .get_str("phase")
        .unwrap()
        == "fencing_rollback"
    {
        changes.extend([
            doc! {"op_lease.phase":"executing", "workspace_operation_claim.phase":"executing"},
            doc! {"record.work.execution":mongodb::bson::Bson::Null},
            doc! {"record.work.execution.clone_depth":99_i64},
        ]);
    } else {
        changes.push(doc! {"record.work.execution":mongodb::bson::serialize_to_document(&custom_execution()).unwrap()});
    }
    for change in changes {
        rows.update_one(filter.clone(), doc! {"$set":change})
            .await
            .unwrap();
        assert_eq!(
            store
                .commit_create_rollback(&ctx, proof.clone(), cause, receipt.clone(), &at)
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            store
                .get_sandbox(&ctx.sandbox_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            SandboxStatus::Provisioning
        );
        rows.replace_one(filter.clone(), original.clone())
            .await
            .unwrap();
    }
    for expected in [Confirmed::Applied(()), Confirmed::Replayed(())] {
        assert_eq!(
            store
                .commit_create_rollback(&ctx, proof.clone(), cause, receipt.clone(), &at)
                .await
                .unwrap(),
            expected
        );
    }
    let child = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(child.status, WorkspaceStatus::Failed);
    assert!(child.work_is_settled());
    let row = rows.find_one(filter).await.unwrap().unwrap();
    assert_eq!(
        row.get_document("op_lease").unwrap(),
        original.get_document("op_lease").unwrap()
    );
    assert!(!row.contains_key("workspace_operation_claim"));
    assert_eq!(
        store
            .get_sandbox(&ctx.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Failed
    );
}

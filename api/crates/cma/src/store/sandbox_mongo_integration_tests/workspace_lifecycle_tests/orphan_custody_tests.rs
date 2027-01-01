use layer2_core::sandbox::WorkspaceScheduling as _;
use super::*;
use crate::store::workspaces::workspace_document;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn scoped_orphan_claim_distinguishes_absent_and_malformed_custody() {
    let (client, name) = database("orphan_snapshot_custody").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let missing_parent = sandbox("sbx_orphan_snapshot");
    let shard = layer2_core::sandbox_shard_id(missing_parent.id.as_str());
    let scope = WorkScope {
        member_instance_id: "scoped-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 0,
    };
    for (id, malformed) in [("wks_absent_lease", false), ("wks_malformed_lease", true)] {
        let child = workspace(&missing_parent, id, id);
        let mut row = workspace_document(&child).unwrap();
        row.remove("op_lease");
        store.workspaces.insert_one(row).await.unwrap();
        let candidate = ScopedCandidate {
            sandbox_id: missing_parent.id.clone(),
            shard_id: shard,
            placement_revision: 0,
            id: child.clone(),
        };
        if malformed {
            let update = store
                .workspaces
                .update_one(
                    doc! {"_id": id},
                    doc! {"$set": {"op_lease": "invalid lease"}},
                )
                .await
                .unwrap();
            assert_eq!(update.modified_count, 1);
        }
        let result = store
            .claim_workspace_work_in(&scope, &candidate, NOW.into(), work_lease_deadline())
            .await;
        if malformed {
            assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
            let stored = store
                .workspaces
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(stored.get_str("op_lease").unwrap(), "invalid lease");
            assert_eq!(
                stored.get_str("work_ready_at").unwrap(),
                child.work.ready_at
            );
        } else {
            assert_eq!(result.unwrap(), None);
            let stored = store
                .workspaces
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap();
            assert!(!stored.contains_key("op_lease"));
            assert_ne!(
                stored.get_str("work_ready_at").unwrap(),
                child.work.ready_at
            );
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn orphan_deferral_preserves_custody_changed_after_the_snapshot() {
    use crate::store::workspace_worker_store::orphan::OrphanDeferral;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let (client, name) = database("orphan_replaced_snapshot").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut child = workspace(
        &sandbox("sbx_orphan_replaced"),
        "wks_orphan_replaced",
        "fixture",
    );
    child.status = WorkspaceStatus::Removing;
    let observed = ActiveOpLease::successor(
        None,
        "fixture-remove".into(),
        MajorOpKind::RemoveWorkspace,
        "first-manager".into(),
        1,
    )
    .unwrap();
    let observed = mongodb::bson::serialize_to_document(&observed).unwrap();
    let mut replacement = observed.clone();
    replacement.insert("owner_member", "second-manager");
    let mut row = workspace_document(&child).unwrap();
    row.insert("op_lease", &replacement);
    store.workspaces.insert_one(row).await.unwrap();
    let stored = || store.workspaces.find_one(doc! {"_id": child.id.as_str()});
    let before = stored().await.unwrap();
    assert_eq!(
        store
            .defer_orphaned_workspace_operation(&child, Some(&observed))
            .await
            .unwrap(),
        OrphanDeferral::Skipped,
    );
    assert_eq!(stored().await.unwrap(), before);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn scoped_orphan_claim_rejects_invalid_numbered_lease_identity() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    let (client, name) = database("orphan_invalid_identity").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_orphan_invalid_identity");
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let scope = WorkScope {
        member_instance_id: "scoped-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 0,
    };
    let valid = ActiveOpLease::successor(
        None,
        "fixture-create".into(),
        MajorOpKind::CreateWorkspace,
        "previous-member".into(),
        1,
    )
    .unwrap();
    use mongodb::bson::Bson;
    let valid = mongodb::bson::serialize_to_document(&valid).unwrap();
    for (id, field, value) in [
        (
            "wks_empty_operation_id",
            "op_id",
            Bson::String(String::new()),
        ),
        ("wks_zero_operation_fence", "op_fence", Bson::Int64(0)),
    ] {
        let child = workspace(&parent, id, id);
        let mut row = workspace_document(&child).unwrap();
        let mut invalid = valid.clone();
        invalid.insert(field, value);
        mongodb::bson::deserialize_from_document::<ActiveOpLease>(invalid.clone()).unwrap();
        row.insert("op_lease", invalid);
        store.workspaces.insert_one(&row).await.unwrap();
        let candidate = ScopedCandidate {
            id: child,
            sandbox_id: parent.id.clone(),
            shard_id: shard,
            placement_revision: 0,
        };
        let result = store
            .claim_workspace_work_in(&scope, &candidate, NOW.into(), work_lease_deadline())
            .await;
        assert!(
            matches!(result, Err(SandboxStoreError::Corrupt(_))),
            "{result:?}"
        );
        let after = store
            .workspaces
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            after.get_i64("revision").unwrap(),
            row.get_i64("revision").unwrap()
        );
        assert_eq!(
            after.get_str("work_ready_at").unwrap(),
            row.get_str("work_ready_at").unwrap()
        );
        assert_eq!(after, row);
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn orphan_claims_reject_scalar_and_wrong_kind_custody() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use mongodb::bson::Bson;

    let (client, name) = database("orphan_invalid_custody").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_orphan_invalid_custody");
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let scope = WorkScope {
        member_instance_id: "scoped-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 0,
    };
    let create = ActiveOpLease::successor(
        None,
        "fixture-create".into(),
        MajorOpKind::CreateWorkspace,
        "previous-member".into(),
        1,
    )
    .unwrap();
    let remove = ActiveOpLease::successor(
        None,
        "fixture-remove".into(),
        MajorOpKind::RemoveWorkspace,
        "previous-member".into(),
        1,
    )
    .unwrap();
    assert!(remove.lease_until_ms < mongodb::bson::DateTime::now().timestamp_millis());
    let remove = mongodb::bson::serialize_to_document(&remove).unwrap();
    let mut malformed_phase = remove.clone();
    malformed_phase.insert("phase", doc! {"executing": Bson::Null});
    assert_eq!(
        mongodb::bson::deserialize_from_document::<ActiveOpLease>(malformed_phase.clone())
            .unwrap()
            .phase,
        layer2_core::sandbox::lifecycle::OpExecPhase::Executing
    );
    for (id, lease, direct, corrupt) in [
        (
            "wks_direct_scalar_lease",
            Bson::String("invalid lease".into()),
            true,
            true,
        ),
        (
            "wks_scoped_wrong_kind",
            Bson::Document(mongodb::bson::serialize_to_document(&create).unwrap()),
            false,
            true,
        ),
        (
            "wks_direct_malformed_phase",
            Bson::Document(malformed_phase.clone()),
            true,
            true,
        ),
        (
            "wks_scoped_malformed_phase",
            Bson::Document(malformed_phase),
            false,
            true,
        ),
        (
            "wks_direct_valid_expired",
            Bson::Document(remove.clone()),
            true,
            false,
        ),
        (
            "wks_scoped_valid_expired",
            Bson::Document(remove),
            false,
            false,
        ),
    ] {
        let mut child = workspace(&parent, id, id);
        child.status = WorkspaceStatus::Removing;
        assert!(child.operation_is_due(NOW));
        let mut row = workspace_document(&child).unwrap();
        row.insert("op_lease", lease);
        store.workspaces.insert_one(&row).await.unwrap();
        let result = if direct {
            store
                .claim_workspace_work(
                    &child.id,
                    scope.member_instance_id,
                    NOW.into(),
                    work_lease_deadline(),
                )
                .await
        } else {
            let candidate = ScopedCandidate {
                id: child,
                sandbox_id: parent.id.clone(),
                shard_id: shard,
                placement_revision: 0,
            };
            store
                .claim_workspace_work_in(&scope, &candidate, NOW.into(), work_lease_deadline())
                .await
        };
        if corrupt {
            assert!(
                matches!(result, Err(SandboxStoreError::Corrupt(_))),
                "{id}: {result:?}"
            );
        } else {
            assert_eq!(result.unwrap(), None, "{id}: orphan work has no parent");
        }
        let after = store
            .workspaces
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        if corrupt {
            assert_eq!(
                after.get_i64("revision").unwrap(),
                row.get_i64("revision").unwrap()
            );
            assert_eq!(
                after.get_str("work_ready_at").unwrap(),
                row.get_str("work_ready_at").unwrap()
            );
            assert_eq!(after, row);
        } else {
            assert_eq!(
                after.get_i64("revision").unwrap(),
                row.get_i64("revision").unwrap() + 1
            );
            assert_ne!(
                after.get_str("work_ready_at").unwrap(),
                row.get_str("work_ready_at").unwrap()
            );
            assert_eq!(after.get("op_lease"), row.get("op_lease"));
        }
    }
    client.database(&name).drop().await.unwrap();
}

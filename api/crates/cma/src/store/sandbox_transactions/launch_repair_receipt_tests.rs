//! Existing receipt and MongoDB snapshot fixtures for launch repair.
mod tests {
    use super::super::takeover_guard_calls::PLACE_GUARD;
    use super::super::{launch_guard_read, LaunchRepairReceipt};
    use crate::store::sandbox_mongo::MongoSandboxStore;
    use crate::store::sandbox_mongo_integration_tests::sandbox;
    use cma_core_store::sandbox_transactions::launch_repair_receipt::{
        LAUNCH_ADDITIONAL_WORKSPACES, LAUNCH_WORKSPACE_LINEAGE, LAUNCH_WORKSPACE_PIN,
    };
    use cma_core_store::sandbox_transactions::sandbox_save::guard_repaired_launch;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::Sandbox;
    use layer2_core::sandbox::SandboxCredentialSource;
    use mongodb::bson::{self, doc, Document};

    fn issued_fields() -> Document {
        doc! {
            "op_lease": {"op_id": "fixture-repair"},
            "shard_id": 5_i32,
            "owner_epoch": 7_i64,
            "runtime_generation": 3_i64,
            "op_quiescence_target": {"kind": "allocation"},
            "op_attempt": 0_i64,
            LAUNCH_WORKSPACE_PIN: {"id": "fixture-default"},
            LAUNCH_WORKSPACE_LINEAGE: {"op_id": "fixture-create", "originating_fence": 1_i64},
            LAUNCH_ADDITIONAL_WORKSPACES: [{"id": "fixture-extra"}],
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn launch_repair_readback_checks_managed_guard_in_the_same_snapshot() {
        use crate::store::sandbox_maintenance::mongo_integration_tests::database;
        use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;

        let (client, name, store) = database().await;
        let mut model = sandbox("sbx_launch_repair_guard");
        let mut row = issued_fields();
        row.insert(
            "shard_id",
            i32::from(layer2_core::sandbox_shard_id(model.id.as_str())),
        );
        let lease = ActiveOpLease::successor(
            None,
            "fixture-repair".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-worker".into(),
            1,
        )
        .unwrap();
        row.insert("op_lease", bson::serialize_to_document(&lease).unwrap());
        row.insert("_id", model.id.as_str());
        row.insert("owner", model.owner.as_str());
        row.insert("status", "provisioning");
        model.hydrate_operation_lease(Some(lease));
        store.sandboxes.insert_one(&row).await.unwrap();

        let mut writer = client.start_session().await.unwrap();
        let guard = guard_repaired_launch(&store, &mut writer, &model, PLACE_GUARD)
            .await
            .unwrap()
            .unwrap();
        let receipt = LaunchRepairReceipt::capture(&row)
            .unwrap()
            .with_guard(Some(guard.clone()));
        assert!(matches_in_snapshot(&store, &receipt, &model).await);

        let db = client.database(&name);
        let debts = db.collection::<Document>(OUTBOX_DEBTS);
        let guard_filter = doc! {"_id": &guard.debt_key};
        debts
            .update_one(
                guard_filter.clone(),
                doc! {"$set": {"payload.mint_op_id": "foreign-fixture"}},
            )
            .await
            .unwrap();
        assert!(!matches_in_snapshot(&store, &receipt, &model).await);
        debts.delete_one(guard_filter).await.unwrap();
        assert!(!matches_in_snapshot(&store, &receipt, &model).await);

        model.credential.source = SandboxCredentialSource::Provided {
            key_sha256: "a".repeat(64),
        };
        assert!(
            guard_repaired_launch(&store, &mut writer, &model, PLACE_GUARD)
                .await
                .unwrap()
                .is_none()
        );
        let provided = LaunchRepairReceipt::capture(&row).unwrap();
        assert!(matches_in_snapshot(&store, &provided, &model).await);
        db.drop().await.unwrap();
    }

    async fn matches_in_snapshot(
        store: &MongoSandboxStore,
        receipt: &LaunchRepairReceipt,
        model: &Sandbox,
    ) -> bool {
        let mut session = store.client.start_session().snapshot(true).await.unwrap();
        let row = store
            .sandboxes
            .find_one(doc! {"_id": model.id.as_str()})
            .session(&mut session)
            .await
            .unwrap();
        receipt
            .matches(
                &mut session,
                row.as_ref(),
                &model.credential.source,
                |session, guard| launch_guard_read(store, session, guard),
            )
            .await
            .unwrap()
    }
}

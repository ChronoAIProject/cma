use super::readback::{
    LAUNCH_ADDITIONAL_WORKSPACES, LAUNCH_WORKSPACE_LINEAGE, LAUNCH_WORKSPACE_PIN,
};
use super::{ApplyError, MongoSandboxStore, SandboxStoreError};
use crate::store::outbox_debts::{GuardRef, WriterError};
use layer2_core::sandbox::Sandbox;
use mongodb::{bson::Document, ClientSession};

const ISSUED_FIELDS: [&str; 9] = [
    "op_lease",
    "shard_id",
    "owner_epoch",
    "runtime_generation",
    "op_quiescence_target",
    "op_attempt",
    LAUNCH_WORKSPACE_PIN,
    LAUNCH_WORKSPACE_LINEAGE,
    LAUNCH_ADDITIONAL_WORKSPACES,
];

pub(super) const CLEARED_FIELDS: [&str; 4] = [
    "op_retry_at_ms",
    "op_rollback_cause",
    "op_committed_phase",
    "op_terminal_result",
];

pub(super) struct LaunchRepairReceipt {
    fields: Document,
    guard: Option<GuardRef>,
}

impl LaunchRepairReceipt {
    pub(super) fn capture(fields: &Document) -> Result<Self, ApplyError> {
        let mut issued = Document::new();
        for field in ISSUED_FIELDS {
            let value = fields.get(field).ok_or_else(|| {
                ApplyError::Domain(SandboxStoreError::Corrupt(format!(
                    "Launch repair did not issue {field}"
                )))
            })?;
            issued.insert(field, value.clone());
        }
        Ok(Self {
            fields: issued,
            guard: None,
        })
    }

    pub(super) fn with_guard(mut self, guard: Option<GuardRef>) -> Self {
        self.guard = guard;
        self
    }

    fn matches_parent(&self, row: &Document) -> bool {
        // Mongo query equality can also match an element in a BSON array.
        self.fields
            .iter()
            .all(|(field, value)| row.get(field) == Some(value))
            && CLEARED_FIELDS.iter().all(|field| !row.contains_key(*field))
    }

    pub(super) async fn matches(
        &self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
        row: Option<&Document>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        if !row.is_some_and(|row| self.matches_parent(row)) {
            return Ok(false);
        }
        match (sandbox.credential.source.is_managed(), &self.guard) {
            (false, None) => Ok(true),
            (true, Some(guard)) => match store.outbox_debts().read_guard(session, guard).await {
                Ok(row) => Ok(row.get_str("status").ok() == Some("guard_pending")),
                Err(WriterError::Mongo(error)) => {
                    Err(SandboxStoreError::Unavailable(error.to_string()))
                }
                Err(_) => Ok(false),
            },
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::sandbox_mongo_integration_tests::sandbox;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::SandboxCredentialSource;
    use mongodb::bson::{self, doc, Bson};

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

    #[test]
    fn readback_requires_every_issued_value_and_cleared_field() {
        let exact = issued_fields();
        let receipt = LaunchRepairReceipt::capture(&exact).unwrap();
        assert!(receipt.matches_parent(&exact));
        for (field, expected) in &exact {
            let mut changed = exact.clone();
            changed.remove(field);
            assert!(!receipt.matches_parent(&changed), "missing {field}");
            assert!(LaunchRepairReceipt::capture(&changed).is_err());
            changed.insert(field, Bson::Array(vec![expected.clone()]));
            assert!(!receipt.matches_parent(&changed), "wrapped {field}");
            let other = match expected {
                Bson::Int32(value) => Bson::Int32(value + 1),
                Bson::Int64(value) => Bson::Int64(value + 1),
                Bson::Document(_) => Bson::Document(doc! {"different": true}),
                Bson::Array(_) => Bson::Array(Vec::new()),
                _ => panic!("unexpected receipt fixture type"),
            };
            changed.insert(field, other);
            assert!(!receipt.matches_parent(&changed), "wrong {field}");
        }
        for field in CLEARED_FIELDS {
            let mut changed = exact.clone();
            changed.insert(field, Bson::Null);
            assert!(!receipt.matches_parent(&changed), "retained {field}");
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
        let guard = store
            .put_launch_repair_mint_guard(&mut writer, &model)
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
        assert!(store
            .put_launch_repair_mint_guard(&mut writer, &model)
            .await
            .unwrap()
            .is_none());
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
            .matches(store, &mut session, row.as_ref(), model)
            .await
            .unwrap()
    }
}

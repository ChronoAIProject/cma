//! Add the owner keyset independently of the deployed convergence receipt.

use mongodb::{bson::doc, Database, IndexModel};
use serde_json::Value;

use crate::atomic_lifecycle::{OUTBOX_DEBTS, SERVICE};
use crate::{Manifest, Release, Result, Runner};

pub(in crate::atomic_lifecycle) async fn manifest(db: &Database) -> Result<Manifest> {
    Ok(Manifest {
        id: Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID,
        prerequisites: &[crate::atomic_lifecycle::MIGRATION_ID],
        definition: "add the outbox debt owner and document ID index",
        schema_fingerprint: crate::describe(register(db)).await?,
    })
}

impl Runner {
    pub const OUTBOX_OWNER_INDEX_MIGRATION_ID: &str = "atomic-lifecycle-v2-outbox-owner-index";

    pub async fn plan_outbox_owner_index(&self) -> Result<Value> {
        let manifest = self.outbox_owner_index_manifest()?;
        self.plan(manifest, inspect(&self.db).await?).await
    }

    pub async fn apply_outbox_owner_index(
        &self,
        checksum: &str,
        release: Release<'_>,
    ) -> Result<Value> {
        let manifest = self.outbox_owner_index_manifest()?;
        self.apply(
            manifest,
            checksum,
            release,
            || inspect(&self.db),
            || register(&self.db),
        )
        .await
    }

    fn outbox_owner_index_manifest(&self) -> Result<Manifest> {
        if self.service != SERVICE {
            return Err("outbox owner index requires the Agent Manager ledger");
        }
        self.manifest(Self::OUTBOX_OWNER_INDEX_MIGRATION_ID)
    }
}

async fn inspect(db: &Database) -> Result<bool> {
    crate::inspect(register(db)).await
}

async fn register(db: &Database) -> Result<()> {
    let owner_index = IndexModel::builder()
        .keys(doc! {"owner_id": 1, "_id": 1})
        .build();
    crate::indexes(db, OUTBOX_DEBTS, vec![owner_index])
        .await
        .map_err(|_| "outbox debt owner index unavailable")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atomic_lifecycle;

    #[tokio::test]
    #[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
    async fn forward_owner_index_preserves_the_convergence_receipt() {
        let db = crate::atomic_lifecycle::migration_fixture().await;
        crate::tests::grant_fixture_operator(&db, atomic_lifecycle::LEDGER).await;
        let runner = atomic_lifecycle::runner(&db).await.unwrap();
        runner.activate("Fixture writers drained").await.unwrap();
        let release = || {
            Release {
            source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        }
        };
        let index = runner
            .manifest(Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID)
            .unwrap();
        let checksum = index.checksum();
        assert_eq!(
            runner.plan_outbox_owner_index().await.unwrap()["postcondition_ready"],
            false
        );
        assert_eq!(
            runner
                .apply_outbox_owner_index(&checksum, release())
                .await
                .unwrap_err(),
            "migration prerequisite is incomplete"
        );
        let base = runner.manifest(atomic_lifecycle::MIGRATION_ID).unwrap();
        let before = base.checksum();
        atomic_lifecycle::apply(&runner, &before, release())
            .await
            .unwrap();
        let ledger = db.collection::<mongodb::bson::Document>(atomic_lifecycle::LEDGER);
        let filter = doc! {"_id": format!("completed:{}", base.id)};
        let base_receipt = ledger.find_one(filter.clone()).await.unwrap().unwrap();

        let outcome = runner
            .apply_outbox_owner_index(&checksum, release())
            .await
            .unwrap();
        assert_eq!(outcome["outcome"], "completed");
        assert_eq!(
            runner.plan_outbox_owner_index().await.unwrap()["postcondition_ready"],
            true
        );
        let replay = runner
            .apply_outbox_owner_index(&checksum, release())
            .await
            .unwrap();
        assert_eq!(replay["outcome"], "already_completed");
        assert_eq!(ledger.find_one(filter).await.unwrap(), Some(base_receipt));
        assert_eq!(
            atomic_lifecycle::manifest(&db).await.unwrap().checksum(),
            before
        );
        db.drop().await.unwrap();
    }
}

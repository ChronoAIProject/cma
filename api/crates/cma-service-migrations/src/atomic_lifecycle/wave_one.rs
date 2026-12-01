//! Compatibility with the immutable Wave 1 cutover receipt.

#[path = "owner_index.rs"]
pub(super) mod owner_index;

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Database,
};

use super::{
    convergence::{allocation_evidence, int, required_string, SANDBOXES},
    debts::{self, Creation, HOME_STORAGE_RELEASE, OUTBOX_DEBTS},
};
use crate::{database_error, effects, schema, Manifest, Result, IO};

const MIGRATION_ID: &str = "atomic-lifecycle-v2-convergence";

pub(super) const MANIFEST: Manifest = Manifest {
    id: MIGRATION_ID,
    prerequisites: &[],
    definition: "register outbox and stream sequence indexes; converge legacy creation and revive; backfill CRC-32 shard buckets",
    // Freeze the Wave 1 descriptor hash so later schema edits cannot alter
    // the identity of already-recorded Wave 1 work.
    schema_fingerprint: [
        0x70, 0xa3, 0x7b, 0xf8, 0xbd, 0xd1, 0xc8, 0xa0, 0x4e, 0x66, 0x0c, 0x8e, 0x64, 0x5c, 0x25,
        0x71, 0xba, 0x5a, 0x17, 0x81, 0xd5, 0xb0, 0x3f, 0xaa, 0x1c, 0x1f, 0xe9, 0x74, 0x83, 0xdd,
        0xab, 0x95,
    ],
};

pub(super) const CREATION_FAILURE_DETAIL: &str =
    "Sandbox creation was interrupted by the lifecycle migration.";

fn candidates() -> Document {
    doc! {
        "status": "failed",
        "record.status": "failed",
        "owner_slot_released": true,
        "record.failure.class": "provisioning_failed",
        "record.failure.detail": CREATION_FAILURE_DETAIL,
        "record.work.step.kind": "none",
        "record.lifecycle.home": Bson::Null,
        "$or": [
            allocation_evidence(),
            doc! {"record.lifecycle.runtime_generation_high_water": {"$gt": 0}},
        ],
    }
}

pub(super) async fn inspect(db: &Database) -> Result<()> {
    if crate::describing() {
        return schema::record(doc! {
            "wave_one_home_release_repair": candidates(),
            "predecessor": MANIFEST.id,
            "predecessor_checksum": MANIFEST.checksum(),
        })
        .map_err(database_error);
    }
    let mut rows = db
        .collection::<Document>(SANDBOXES)
        .find(candidates())
        .max_time(IO)
        .await
        .map_err(database_error)?;
    while let Some(row) = rows.try_next().await.map_err(database_error)? {
        let repair = Repair::read(&row)?;
        if db
            .collection::<Document>(OUTBOX_DEBTS)
            .find_one(repair.effect_filter())
            .max_time(IO)
            .await
            .map_err(database_error)?
            .is_none()
        {
            schema::missing();
        }
    }
    Ok(())
}

pub(super) async fn apply(db: &Database) -> Result<()> {
    let sandboxes = db.collection::<Document>(SANDBOXES);
    let mut rows = sandboxes
        .find(candidates())
        .projection(doc! {"_id": 1})
        .max_time(IO)
        .await
        .map_err(database_error)?;
    while let Some(row) = rows.try_next().await.map_err(database_error)? {
        let id = required_string(&row, "_id")?;
        effects::fenced_transaction(db, "repair Wave 1 home release", async |session| {
            repair_one(db, session, id).await
        })
        .await?;
    }
    Ok(())
}

async fn repair_one(db: &Database, session: &mut ClientSession, id: &str) -> Result<()> {
    let mut filter = candidates();
    filter.insert("_id", id);
    let Some(row) = db
        .collection::<Document>(SANDBOXES)
        .find_one(filter)
        .session(&mut *session)
        .await
        .map_err(database_error)?
    else {
        return Ok(());
    };
    let repair = Repair::read(&row)?;
    debts::insert(
        db,
        session,
        &repair.creation(),
        HOME_STORAGE_RELEASE,
        repair.payload.clone(),
    )
    .await
}

struct Repair<'a> {
    id: &'a str,
    owner: &'a str,
    shard: &'a Bson,
    fence: i64,
    payload: Document,
}

impl<'a> Repair<'a> {
    fn read(row: &'a Document) -> Result<Self> {
        let id = required_string(row, "_id")?;
        let owner = required_string(row, "owner")?;
        let record = row
            .get_document("record")
            .map_err(|_| "missing Wave 1 sandbox record")?;
        if required_string(record, "id")? != id || required_string(record, "owner")? != owner {
            return Err("invalid Wave 1 sandbox lineage");
        }
        let work = record
            .get_document("work")
            .map_err(|_| "missing Wave 1 sandbox work")?;
        // Wave 1 increments next_fence as it publishes the failure.
        let next_fence = int(work, "next_fence")?;
        if next_fence <= 1 {
            return Err("invalid Wave 1 sandbox fence");
        }
        let shard = row.get("shard_id").ok_or("missing Wave 1 sandbox shard")?;
        // Wave 1 could clear an unbound provision reservation. The generation
        // high-water mark cannot identify the original provider allocation.
        let payload = debts::home_storage_payload(record, id)?
            .ok_or("Wave 1 allocation evidence requires operator reconciliation")?;
        Ok(Self {
            id,
            owner,
            shard,
            fence: next_fence - 1,
            payload,
        })
    }

    fn creation(&self) -> Creation<'_> {
        Creation {
            id: self.id,
            owner: self.owner,
            fence: self.fence,
            now: DateTime::now(),
            shard: self.shard,
        }
    }

    fn effect_filter(&self) -> Document {
        debts::immutable_debt(&self.creation(), HOME_STORAGE_RELEASE, &self.payload)
    }
}

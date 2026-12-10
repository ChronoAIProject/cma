use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Database,
};

use crate::{database_error, effects, schema, Result, IO};

use super::{capture_hold_release, debts};

pub(super) const SANDBOXES: &str = "sandboxes";
const PROVISIONING: &str = "provisioning";
const INSTALLING: &str = "installing";
const PROVISION_RUNTIME: &str = "provision_runtime";
const CREDENTIAL_ROTATING: &str = "credential_rotating";
const ACTIVE: &str = "active";
const REVIVING: &str = "reviving";
const RUN_LIFECYCLE_OPERATION: &str = "run_lifecycle_operation";
const REVIVE: &str = "revive";
const FAILED: &str = "failed";
const PAUSED: &str = "paused";
const INVALID: &str = "invalid legacy sandbox record";

pub(super) fn candidates() -> Document {
    doc! {
        "retired_at": Bson::Null,
        "$expr": {"$eq": ["$status", "$record.status"]},
        "$or": [
            {"status": {"$in": [INSTALLING, CREDENTIAL_ROTATING]}},
            {"status": PROVISIONING, "$or": [
                {"work_pending": true, "record.work.step.kind": PROVISION_RUNTIME},
                allocation_evidence(),
            ]},
            {"status": REVIVING, "work_pending": true, "record.work.step.kind": RUN_LIFECYCLE_OPERATION,
             "record.lifecycle.operation.purpose": REVIVE},
        ],
    }
}

pub(super) fn allocation_evidence() -> Document {
    doc! {"$or": [
        {"record.runtime": {"$ne": Bson::Null}},
        {"record.lifecycle.runtime_provision": {"$ne": Bson::Null}},
    ]}
}

fn capture_hold_candidates() -> Document {
    // Include malformed non-null holds in the postcondition. The release
    // transition must validate the exact predecessor before clearing it.
    doc! {
        "$expr": { "$not": [{ "$in": [
            { "$type": "$record.lifecycle.checkpoint_capture" }, ["missing", "null"],
        ] }] },
    }
}

pub(super) async fn inspect(db: &Database, completed: bool) -> Result<()> {
    schema::absent(db, SANDBOXES, capture_hold_candidates())
        .await
        .map_err(database_error)?;
    // Check both projections without the candidate filter. A malformed row
    // that is unsafe to rewrite must still prevent the reader cutover.
    schema::absent(
        db,
        SANDBOXES,
        doc! {"$or": [
            {"status": {"$in": [INSTALLING, CREDENTIAL_ROTATING]}},
            {"record.status": {"$in": [INSTALLING, CREDENTIAL_ROTATING]}},
        ]},
    )
    .await
    .map_err(database_error)?;
    if !completed {
        schema::absent(
            db,
            SANDBOXES,
            doc! {"$or": [candidates(), doc! {"$and": [
                {"$or": [{"status": PROVISIONING}, {"record.status": PROVISIONING}]},
                allocation_evidence(),
            ]} ]},
        )
        .await
        .map_err(database_error)?;
    }
    Ok(())
}

pub(super) async fn apply(db: &Database) -> Result<()> {
    release_capture_holds(db).await?;
    let sandboxes = db.collection::<Document>(SANDBOXES);
    let mut rows = sandboxes
        .find(candidates())
        .projection(doc! {"_id": 1})
        .max_time(IO)
        .await
        .map_err(database_error)?;
    let mut changed = 0_u64;
    while let Some(row) = rows.try_next().await.map_err(database_error)? {
        let id = row.get_str("_id").map_err(|_| INVALID)?;
        let count = effects::fenced_transaction(db, "converge sandbox", async |session| {
            converge_one(db, session, id).await
        })
        .await?;
        changed += u64::from(count);
    }
    tracing::info!(changed, "Legacy sandbox lifecycle convergence finished");
    Ok(())
}

async fn release_capture_holds(db: &Database) -> Result<()> {
    let sandboxes = db.collection::<Document>(SANDBOXES);
    let mut rows = sandboxes
        .find(capture_hold_candidates())
        .projection(doc! {"_id": 1})
        .max_time(IO)
        .await
        .map_err(database_error)?;
    while let Some(row) = rows.try_next().await.map_err(database_error)? {
        let mut filter = capture_hold_candidates();
        filter.insert("_id", required_string(&row, "_id")?);
        effects::fenced_transaction(db, "release predecessor checkpoint hold", async |session| {
            if let Some(row) = sandboxes
                .find_one(filter)
                .session(&mut *session)
                .await
                .map_err(database_error)?
            {
                capture_hold_release::release(db, session, &row).await?;
            }
            Ok(())
        })
        .await?;
    }
    Ok(())
}

async fn converge_one(db: &Database, session: &mut ClientSession, id: &str) -> Result<bool> {
    let sandboxes = db.collection::<Document>(SANDBOXES);
    let mut filter = candidates();
    filter.insert("_id", id);
    let Some(row) = sandboxes
        .find_one(filter.clone())
        .session(&mut *session)
        .await
        .map_err(database_error)?
    else {
        return Ok(false);
    };
    let owner = required_string(&row, "owner")?;
    let status = required_string(&row, "status")?;
    let record = row.get_document("record").map_err(|_| INVALID)?;
    if required_string(record, "id")? != id || required_string(record, "owner")? != owner {
        return Err(INVALID);
    }
    let work = record.get_document("work").map_err(|_| INVALID)?;
    let fence = int(work, "next_fence")?;
    let next_fence = fence.checked_add(1).ok_or(INVALID)?;
    let revision = int(&row, "revision")?;
    let next_revision = revision.checked_add(1).ok_or(INVALID)?;
    if revision <= 0 || int(record, "revision")? != revision || fence <= 0 {
        return Err(INVALID);
    }

    let now = DateTime::now();
    let seconds = now.timestamp_millis().div_euclid(1_000);
    let stamp = DateTime::from_millis(seconds * 1_000)
        .try_to_rfc3339_string()
        .map_err(|_| INVALID)?;
    let mut set = doc! {
        "work_pending": false, "work_ready_at": &stamp, "work_lease_expires_at": Bson::Null,
        "updated_at": &stamp, "record.updated_at": &stamp,
        "revision": next_revision, "record.revision": next_revision,
        "record.work.attempts": 0,
        "record.work.ready_at": &stamp, "record.work.next_fence": next_fence,
    };
    // The current strict reader has no work step; a settled row omits it.
    let mut unset = doc! {"record.work.lease": "", "record.work.step": ""};
    if status != CREDENTIAL_ROTATING {
        unset.extend(doc! {
            "record.lifecycle.operation": "",
            "record.lifecycle.runtime_provision": "",
            "record.lifecycle.failed_provision": "",
            "record.lifecycle.unpublished_recovery": "",
            "record.lifecycle.unpublished_recovery_attempted": "",
        });
    }

    let target = if status == CREDENTIAL_ROTATING {
        // Rotation is credential maintenance on a running sandbox. Keep the
        // runtime, current and pending credentials, and revocation evidence.
        ACTIVE
    } else if status == REVIVING {
        prepare_paused(record, &mut set, &mut unset)?;
        PAUSED
    } else {
        let shard = row
            .get("shard_id")
            .cloned()
            .unwrap_or_else(|| Bson::Int32(i32::from(debts::sandbox_shard_id(id))));
        debts::enqueue(
            db,
            session,
            record,
            &debts::Creation {
                id,
                owner,
                fence,
                now,
                shard: &shard,
            },
        )
        .await?;
        set.insert("shard_id", shard);
        set.insert("owner_slot_released", true);
        // The repair predicate uses Wave 1's original failure detail.
        set.insert(
            "record.failure",
            doc! {
                "class": "provisioning_failed",
                "detail": "Sandbox creation was interrupted during the lifecycle cutover.",
            },
        );
        FAILED
    };
    set.insert("status", target);
    set.insert("record.status", target);
    filter.insert("revision", revision);
    let result = sandboxes
        .update_one(filter, doc! {"$set": set, "$unset": unset})
        .session(session)
        .await
        .map_err(database_error)?;
    if result.modified_count != 1 {
        return Err("legacy sandbox changed during convergence");
    }
    Ok(true)
}

fn prepare_paused(record: &Document, set: &mut Document, unset: &mut Document) -> Result<()> {
    let lifecycle = record.get_document("lifecycle").map_err(|_| INVALID)?;
    if let Some(runtime) = optional_document(record, "runtime")? {
        // A retained provider object still identifies the home after cutover.
        // The migration runs only after in-flight legacy effects have drained.
        if let Some(home) = optional_document(lifecycle, "home")? {
            if optional_document(home, "receipt")?.is_some() {
                set.insert("record.lifecycle.suspended_runtime", runtime.clone());
            }
        }
    }
    set.insert("runtime_version", Bson::Null);
    unset.extend(doc! {
        "record.runtime": "",
        "record.failure": "",
    });
    if optional_document(lifecycle, "home_recovery")?.is_some() {
        unset.insert("record.lifecycle.home_recovery.resume_pause", "");
    }
    Ok(())
}

pub(super) fn required_string<'a>(row: &'a Document, key: &str) -> Result<&'a str> {
    row.get_str(key)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or(INVALID)
}

pub(super) fn optional_document<'a>(row: &'a Document, key: &str) -> Result<Option<&'a Document>> {
    match row.get(key) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(value)) => Ok(Some(value)),
        _ => Err(INVALID),
    }
}

pub(super) fn int(row: &Document, key: &str) -> Result<i64> {
    match row.get(key) {
        Some(Bson::Int32(value)) => Ok(i64::from(*value)),
        Some(Bson::Int64(value)) => Ok(*value),
        _ => Err(INVALID),
    }
}

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Database,
};

use crate::capture_custody::{capture_release_candidate, CaptureReleaseCandidate};
use crate::convergence_rules::{
    convergence_action, convergence_counters, convergence_document, convergence_identity,
    convergence_integer, convergence_nonempty, convergence_shard, convergence_work,
    convergence_write_confirmed, paused_recovery_unset, requires_predecessor_inventory,
    suspended_runtime, ConvergenceAction, ConvergenceDocument, ConvergenceShard,
    StoredConvergenceInteger,
};
use crate::{database_error, effects, schema, Result, IO};

use super::{capture_hold_release, debts};

pub(super) const SANDBOXES: &str = "sandboxes";
const PROVISIONING: &str = "provisioning";
const INSTALLING: &str = "installing";
const PROVISION_RUNTIME: &str = "provision_runtime";
const CREDENTIAL_ROTATING: &str = "credential_rotating";
const REVIVING: &str = "reviving";
const RUN_LIFECYCLE_OPERATION: &str = "run_lifecycle_operation";
const REVIVE: &str = "revive";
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
    if requires_predecessor_inventory(completed) {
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
            let observed = sandboxes
                .find_one(filter)
                .session(&mut *session)
                .await
                .map_err(database_error)?;
            if let CaptureReleaseCandidate::StillHeld(row) = capture_release_candidate(observed) {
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
    let record_id = required_string(record, "id")?;
    if !convergence_identity(id, owner, record_id, required_string(record, "owner")?) {
        return Err(INVALID);
    }
    let work = record.get_document("work").map_err(|_| INVALID)?;
    let fence = int(work, "next_fence")?;
    let revision = int(&row, "revision")?;
    let (next_revision, next_fence) =
        convergence_counters(revision, int(record, "revision")?, fence).ok_or(INVALID)?;
    let action = convergence_action(status);
    let disposition = convergence_work(action);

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
    if disposition.clear_operation {
        unset.extend(doc! {
            "record.lifecycle.operation": "",
            "record.lifecycle.runtime_provision": "",
            "record.lifecycle.failed_provision": "",
            "record.lifecycle.unpublished_recovery": "",
            "record.lifecycle.unpublished_recovery_attempted": "",
        });
    }

    match action {
        ConvergenceAction::KeepActive => {}
        ConvergenceAction::ReturnPaused => {
            prepare_paused(record, &mut set, &mut unset)?;
        }
        ConvergenceAction::FailProvisioning => {
            let shard = match convergence_shard(row.get("shard_id").cloned()) {
                ConvergenceShard::Preserve(shard) => shard,
                ConvergenceShard::DeriveFromId => {
                    Bson::Int32(i32::from(debts::sandbox_shard_id(id)))
                }
            };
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
            set.insert("owner_slot_released", disposition.release_owner_slot);
            // The repair predicate uses Wave 1's original failure detail.
            set.insert(
                "record.failure",
                doc! {
                    "class": "provisioning_failed",
                    "detail": "Sandbox creation was interrupted during the lifecycle cutover.",
                },
            );
        }
    }
    set.insert("status", disposition.status);
    set.insert("record.status", disposition.status);
    filter.insert("revision", revision);
    let result = sandboxes
        .update_one(filter, doc! {"$set": set, "$unset": unset})
        .session(session)
        .await
        .map_err(database_error)?;
    if !convergence_write_confirmed(result.modified_count) {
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
            if let Some(runtime) =
                suspended_runtime(Some(runtime), optional_document(home, "receipt")?.is_some())
            {
                set.insert("record.lifecycle.suspended_runtime", runtime.clone());
            }
        }
    }
    set.insert("runtime_version", Bson::Null);
    unset.extend(doc! {
        "record.runtime": "",
        "record.failure": "",
    });
    if let Some(path) = paused_recovery_unset(optional_document(lifecycle, "home_recovery")?) {
        unset.insert(path, "");
    }
    Ok(())
}

// formal: core — Project the driver's string result and require its nonempty value. | convergence_rules::convergence_nonempty
pub(super) fn required_string<'a>(row: &'a Document, key: &str) -> Result<&'a str> {
    convergence_nonempty(row.get_str(key).ok()).ok_or(INVALID)
}

// formal: core — Project the driver's type tag and preserve, omit or refuse the field. | convergence_rules::convergence_document
pub(super) fn optional_document<'a>(row: &'a Document, key: &str) -> Result<Option<&'a Document>> {
    convergence_document(match row.get(key) {
        None | Some(Bson::Null) => ConvergenceDocument::Absent,
        Some(Bson::Document(value)) => ConvergenceDocument::Present(value),
        _ => ConvergenceDocument::Invalid,
    })
}

// formal: core — Read the driver's integer variants and preserve their numeric value. | convergence_rules::convergence_integer
pub(super) fn int(row: &Document, key: &str) -> Result<i64> {
    convergence_integer(match row.get(key) {
        Some(Bson::Int32(value)) => StoredConvergenceInteger::Narrow(*value),
        Some(Bson::Int64(value)) => StoredConvergenceInteger::Wide(*value),
        _ => StoredConvergenceInteger::Invalid,
    })
    .ok_or(INVALID)
}

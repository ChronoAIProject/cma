//! Abandon predecessor capture custody during the fenced lifecycle cutover.

use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Database,
};
use sha2::{Digest, Sha256};

use crate::{database_error, Result};

use super::convergence::{int, optional_document, required_string, SANDBOXES};

const HOLD: &str = "record.lifecycle.checkpoint_capture";
const OUTCOME: &str = "checkpoint_capture_outcome";
const EPOCH: &str = "record.lifecycle.checkpoint_epoch_high_water";
const INVALID_HOLD: &str = "invalid predecessor checkpoint capture hold";
const STALE_HOLD: &str = "predecessor checkpoint capture fence changed during convergence";

/// Called with the predecessor row from the runner's fenced transaction.
pub(super) async fn release(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
) -> Result<()> {
    let id = required_string(row, "_id")?;
    let record = row.get_document("record").map_err(|_| INVALID_HOLD)?;
    let lifecycle = record.get_document("lifecycle").map_err(|_| INVALID_HOLD)?;
    let hold = lifecycle
        .get_document("checkpoint_capture")
        .map_err(|_| INVALID_HOLD)?;
    let work = hold.get_document("work").map_err(|_| INVALID_HOLD)?;
    let revision = int(row, "revision")?;
    let next_fence = int(work, "next_fence")?;
    if revision <= 0 || int(record, "revision")? != revision || next_fence <= 0 {
        return Err(INVALID_HOLD);
    }
    if let Some(lease) = optional_document(work, "lease")? {
        let lease_fence = int(lease, "fence")?;
        if lease_fence <= 0
            || lease_fence >= next_fence
            || required_string(lease, "holder")?.trim().is_empty()
            || DateTime::parse_rfc3339_str(required_string(lease, "expires_at")?).is_err()
        {
            return Err(INVALID_HOLD);
        }
    }

    let fences = doc! {
        "_id": id,
        "revision": revision,
        "record.revision": revision,
        "op_fence": exact_field(row, "op_fence"),
        "op_lease": exact_field(row, "op_lease"),
        "record.lifecycle.checkpoint_capture.work.next_fence": next_fence,
        "record.lifecycle.checkpoint_capture.work.lease": exact_field(work, "lease"),
    };
    let sandboxes = db.collection::<Document>(SANDBOXES);
    let current_fence = sandboxes
        .find_one(fences.clone())
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await
        .map_err(database_error)?;
    if current_fence.is_none() {
        return Err(STALE_HOLD);
    }

    let runtime = hold.get_document("runtime").map_err(|_| INVALID_HOLD)?;
    let epoch = int(hold, "checkpoint_epoch")?;
    let high_water = lifecycle
        .get("checkpoint_epoch_high_water")
        .map_or(Ok(0), |_| int(lifecycle, "checkpoint_epoch_high_water"))?;
    if required_string(record, "id")? != id
        || record.get_document("runtime").ok() != Some(runtime)
        || !matches!(hold.get_str("phase"), Ok("capture" | "resume_writers"))
        || epoch <= 0
        || high_water < 0
    {
        return Err(INVALID_HOLD);
    }
    let capture_id = release_token(id, lifecycle, hold)?;
    let next_revision = revision.checked_add(1).ok_or(INVALID_HOLD)?;
    let filter = doc! {"$and": [fences, doc! {
        "record.id": id,
        "record.runtime": {"$eq": runtime},
        "record.lifecycle.next_authority": int(lifecycle, "next_authority")?,
        (EPOCH): exact_field(lifecycle, "checkpoint_epoch_high_water"),
        (HOLD): {"$eq": hold},
        (OUTCOME): {"$exists": false},
    }]};
    let change = doc! {
        "$set": {
            "revision": next_revision,
            "record.revision": next_revision,
            (EPOCH): epoch.max(high_water),
            (OUTCOME): {
                "outcome": "abandoned",
                "capture_id": capture_id,
                "abandoned_at": DateTime::now(),
                "predecessor": hold,
            },
        },
        "$unset": {(HOLD): ""},
    };
    let result = sandboxes
        .update_one(filter, change)
        .session(session)
        .await
        .map_err(database_error)?;
    if result.modified_count != 1 {
        return Err(STALE_HOLD);
    }
    Ok(())
}

fn exact_field(row: &Document, key: &str) -> Document {
    match row.get(key) {
        None => doc! {"$exists": false},
        Some(Bson::Null) => doc! {"$type": "null"},
        Some(value) => doc! {"$eq": value},
    }
}

fn release_token<'a>(id: &str, lifecycle: &Document, hold: &'a Document) -> Result<&'a str> {
    let authority = hold.get_document("authority").map_err(|_| INVALID_HOLD)?;
    let generation = int(authority, "generation")?;
    let operation_id = required_string(authority, "operation_id")?;
    if generation <= 0
        || generation >= int(lifecycle, "next_authority")?
        || operation_id != format!("sandbox-lifecycle-v1:{id}:{generation}")
        || DateTime::parse_rfc3339_str(required_string(authority, "requested_at")?).is_err()
    {
        return Err(INVALID_HOLD);
    }
    let resume_generation = authority
        .get("writer_resume_generation")
        .map_or(Ok(0), |_| int(authority, "writer_resume_generation"))?;
    let expected = match resume_generation {
        0 => Sha256::digest(operation_id.as_bytes()),
        1.. => Sha256::digest(format!("{operation_id}:writer-hold:{resume_generation}")),
        _ => return Err(INVALID_HOLD),
    };
    let token = required_string(authority, "writer_resume_token")?;
    if token != format!("{expected:x}") {
        return Err(INVALID_HOLD);
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-09-05T00:30:00Z";

    fn predecessor(id: &str, phase: &str, resume_generation: i64) -> Document {
        let operation_id = format!("sandbox-lifecycle-v1:{id}:3");
        let token = if resume_generation == 0 {
            Sha256::digest(operation_id.as_bytes())
        } else {
            Sha256::digest(format!("{operation_id}:writer-hold:{resume_generation}"))
        };
        let runtime = doc! {
            "runtime_id": "fixture-runtime", "runtime_version": "fixture-image",
            "provision_generation": 1_i64, "bound_at": AT,
        };
        doc! {
            "_id": id, "status": "active", "revision": 4_i64,
            "record": {
                "id": id, "status": "active", "revision": 4_i64, "runtime": &runtime,
                "lifecycle": {
                    "next_authority": 4_i64,
                    "checkpoints": {"latest": {"epoch": 6_i64}},
                    "checkpoint_capture": {
                        "authority": {
                            "operation_id": operation_id, "generation": 3_i64, "requested_at": AT,
                            "writer_resume_token": format!("{token:x}"),
                            "writer_resume_generation": resume_generation,
                        },
                        "runtime": &runtime, "checkpoint_epoch": 7_i64, "phase": phase,
                        "work": {
                            "step": {"kind": "run_lifecycle_operation"}, "ready_at": AT,
                            "attempts": 0_i64, "next_fence": 5_i64,
                            "lease": {"holder": "fixture-writer", "fence": 4_i64, "expires_at": AT},
                        },
                    },
                },
            },
        }
    }

    #[tokio::test]
    #[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
    async fn releases_predecessor_capture_holds_and_preserves_abandonment_evidence() {
        let db = crate::tests::fixture().await;
        let sandboxes = db.collection::<Document>(SANDBOXES);
        for (id, phase, generation) in [
            ("sbx_capture", "capture", 0),
            ("sbx_resume", "resume_writers", 2),
        ] {
            let row = predecessor(id, phase, generation);
            sandboxes.insert_one(row.clone()).await.unwrap();
            let mut transaction = crate::transaction::start(&db).await.unwrap();
            release(&db, &mut transaction, &row).await.unwrap();
            crate::transaction::commit(transaction).await.unwrap();

            let mut after = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
            let outcome = after
                .remove(OUTCOME)
                .unwrap()
                .as_document()
                .unwrap()
                .clone();
            let mut expected = row;
            expected.insert("revision", 5_i64);
            let record = expected.get_document_mut("record").unwrap();
            record.insert("revision", 5_i64);
            let lifecycle = record.get_document_mut("lifecycle").unwrap();
            let hold = lifecycle.remove("checkpoint_capture").unwrap();
            lifecycle.insert("checkpoint_epoch_high_water", 7_i64);
            assert_eq!(after, expected);
            assert_eq!(outcome.get_str("outcome").unwrap(), "abandoned");
            assert!(outcome.get_datetime("abandoned_at").is_ok());
            assert_eq!(outcome.get("predecessor"), Some(&hold));
            assert_eq!(
                outcome.get_str("capture_id").unwrap(),
                hold.as_document()
                    .unwrap()
                    .get_document("authority")
                    .unwrap()
                    .get_str("writer_resume_token")
                    .unwrap(),
            );
        }
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
    async fn refuses_a_stale_capture_fence_before_inspecting_the_predecessor_token() {
        let db = crate::tests::fixture().await;
        let sandboxes = db.collection::<Document>(SANDBOXES);
        let id = "sbx_stale_capture";
        let mut predecessor = predecessor(id, "resume_writers", 0);
        sandboxes.insert_one(predecessor.clone()).await.unwrap();
        let key = doc! {"_id": id};
        sandboxes
            .update_one(
                key.clone(),
                doc! {"$set": {
                    "record.lifecycle.checkpoint_capture.work.next_fence": 6_i64,
                    "record.lifecycle.checkpoint_capture.work.lease.fence": 5_i64,
                }},
            )
            .await
            .unwrap();
        let current = sandboxes.find_one(key.clone()).await.unwrap().unwrap();
        predecessor
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("lifecycle")
            .unwrap()
            .get_document_mut("checkpoint_capture")
            .unwrap()
            .get_document_mut("authority")
            .unwrap()
            .insert("writer_resume_token", "forged");

        let mut transaction = crate::transaction::start(&db).await.unwrap();
        assert_eq!(
            release(&db, &mut transaction, &predecessor).await,
            Err(STALE_HOLD)
        );
        crate::transaction::commit(transaction).await.unwrap();
        assert_eq!(sandboxes.find_one(key).await.unwrap(), Some(current));
        db.drop().await.unwrap();
    }
}

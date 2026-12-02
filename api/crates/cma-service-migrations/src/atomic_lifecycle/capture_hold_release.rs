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
    let mut fence_matches = vec![
        same_value("$revision", row.get("revision")),
        same_value("$record.revision", record.get("revision")),
        same_value("$op_fence", row.get("op_fence")),
        same_value("$op_lease", row.get("op_lease")),
        same_value(
            "$record.lifecycle.checkpoint_capture.work.next_fence",
            work.get("next_fence"),
        ),
        same_value(
            "$record.lifecycle.checkpoint_capture.work.lease",
            work.get("lease"),
        ),
    ];
    // MongoDB can equate unlike numeric types within otherwise equal documents.
    if let Ok(lease) = row.get_document("op_lease") {
        fence_matches.push(same_value("$op_lease.op_fence", lease.get("op_fence")));
        fence_matches.push(same_value(
            "$op_lease.admitted_fence",
            lease.get("admitted_fence"),
        ));
    }
    if let Ok(lease) = work.get_document("lease") {
        fence_matches.push(same_value(
            "$record.lifecycle.checkpoint_capture.work.lease.fence",
            lease.get("fence"),
        ));
    }
    let fences = doc! {"_id": id, "$expr": {"$and": fence_matches}};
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

    let revision = int(row, "revision").map_err(|_| INVALID_HOLD)?;
    if revision <= 0 || int(record, "revision").map_err(|_| INVALID_HOLD)? != revision {
        return Err(INVALID_HOLD);
    }
    if !matches!(row.get("op_fence"), None | Some(Bson::Null))
        && int(row, "op_fence").map_err(|_| INVALID_HOLD)? < 0
    {
        return Err(INVALID_HOLD);
    }
    if let Some(lease) = optional_document(row, "op_lease").map_err(|_| INVALID_HOLD)? {
        let fence = int(lease, "op_fence").map_err(|_| INVALID_HOLD)?;
        if fence <= 0
            || (!matches!(lease.get("admitted_fence"), None | Some(Bson::Null))
                && !(1..=fence).contains(&int(lease, "admitted_fence").map_err(|_| INVALID_HOLD)?))
        {
            return Err(INVALID_HOLD);
        }
    }

    let runtime = hold.get_document("runtime").map_err(|_| INVALID_HOLD)?;
    validate_runtime(runtime)?;
    validate_work(work)?;
    let epoch = int(hold, "checkpoint_epoch").map_err(|_| INVALID_HOLD)?;
    let high_water = lifecycle
        .get("checkpoint_epoch_high_water")
        .map_or(Ok(0), |_| int(lifecycle, "checkpoint_epoch_high_water"))
        .map_err(|_| INVALID_HOLD)?;
    let status = required_string(row, "status").map_err(|_| INVALID_HOLD)?;
    if record.get_str("id").ok() != Some(id)
        || !matches!(status, "active" | "retiring" | "failed")
        || record.get_str("status").ok() != Some(status)
        || !matches!(lifecycle.get("operation"), None | Some(Bson::Null))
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
        "$expr": {"$and": [
            same_value("$record.id", record.get("id")),
            same_value("$status", row.get("status")),
            same_value("$record.status", record.get("status")),
            same_value("$record.runtime", record.get("runtime")),
            same_value("$record.lifecycle.operation", lifecycle.get("operation")),
            same_value("$record.lifecycle.next_authority", lifecycle.get("next_authority")),
            same_value("$record.lifecycle.checkpoint_epoch_high_water", lifecycle.get("checkpoint_epoch_high_water")),
            same_value("$record.lifecycle.checkpoint_capture", lifecycle.get("checkpoint_capture")),
        ]},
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

// Query predicates can match array elements. Compare the field itself and its
// BSON type, including when the snapshot has no field at all.
fn same_value(path: &str, value: Option<&Bson>) -> Document {
    match value {
        None => doc! {"$eq": [{"$type": path}, "missing"]},
        Some(value) => {
            let expected = doc! {"$literal": value};
            doc! {"$and": [
                {"$eq": [{"$type": path}, {"$type": &expected}]},
                {"$eq": [path, &expected]},
            ]}
        }
    }
}

fn valid_timestamp(row: &Document, key: &str) -> bool {
    row.get_str(key).is_ok_and(|value| {
        let bytes = value.as_bytes();
        bytes.len() == 20
            && bytes
                .iter()
                .copied()
                .enumerate()
                .all(|(index, byte)| match index {
                    4 | 7 => byte == b'-',
                    10 => byte == b'T',
                    13 | 16 => byte == b':',
                    17 => matches!(byte, b'0'..=b'5'),
                    19 => byte == b'Z',
                    _ => byte.is_ascii_digit(),
                })
            && DateTime::parse_rfc3339_str(value).is_ok_and(|at| at.timestamp_millis() >= 0)
    })
}

fn validate_runtime(runtime: &Document) -> Result<()> {
    let generation = match runtime.get("provision_generation") {
        None | Some(Bson::Null) => None,
        Some(_) => Some(int(runtime, "provision_generation").map_err(|_| INVALID_HOLD)?),
    };
    let valid_boot_id = match runtime.get("boot_id") {
        None | Some(Bson::Null) => true,
        Some(Bson::String(boot)) => {
            generation.is_some()
                && boot.len() == 32
                && boot
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }
        _ => false,
    };
    let has_runtime_identity = ["runtime_id", "runtime_version"].iter().all(|key| {
        runtime
            .get_str(key)
            .is_ok_and(|value| !value.trim().is_empty())
    });
    if !has_runtime_identity
        || !valid_timestamp(runtime, "bound_at")
        || generation.is_some_and(|generation| generation <= 0)
        || !valid_boot_id
        || runtime.keys().any(|key| {
            !matches!(
                key.as_str(),
                "runtime_id" | "runtime_version" | "bound_at" | "provision_generation" | "boot_id"
            )
        })
    {
        return Err(INVALID_HOLD);
    }
    Ok(())
}

fn validate_work(work: &Document) -> Result<()> {
    let step = work.get_document("step").map_err(|_| INVALID_HOLD)?;
    let next_fence = int(work, "next_fence").map_err(|_| INVALID_HOLD)?;
    let attempts = int(work, "attempts").map_err(|_| INVALID_HOLD)?;
    if step.len() != 1
        || !matches!(step.get_str("kind"), Ok("run_lifecycle_operation"))
        || !valid_timestamp(work, "ready_at")
        || u32::try_from(attempts).is_err()
        || next_fence <= 0
        || !work.iter().all(|(key, value)| valid_work_field(key, value))
    {
        return Err(INVALID_HOLD);
    }
    if let Some(lease) = optional_document(work, "lease").map_err(|_| INVALID_HOLD)? {
        let fence = int(lease, "fence").map_err(|_| INVALID_HOLD)?;
        if lease.len() != 3
            || fence <= 0
            || fence >= next_fence
            || !lease
                .get_str("holder")
                .is_ok_and(|holder| !holder.trim().is_empty())
            || !valid_timestamp(lease, "expires_at")
        {
            return Err(INVALID_HOLD);
        }
    }
    Ok(())
}

fn valid_work_field(key: &str, value: &Bson) -> bool {
    match (key, value) {
        ("step" | "ready_at" | "attempts" | "next_fence" | "lease", _) => true,
        (
            "authority_protocol"
            | "execution"
            | "prepared_installation_digest"
            | "retirement_credential_recovery",
            Bson::Null,
        ) => true,
        ("authority_protocol", Bson::String(protocol)) => protocol == "renewed_v1",
        ("prepared_installation_digest", Bson::String(_)) => true,
        ("execution", Bson::Document(execution)) => {
            execution.len() == 3
                && int(execution, "command_timeout_seconds").is_ok_and(|seconds| seconds >= 0)
                && int(execution, "total_timeout_seconds").is_ok_and(|seconds| seconds >= 0)
                && int(execution, "clone_depth").is_ok_and(|depth| u32::try_from(depth).is_ok())
        }
        ("retirement_credential_recovery", Bson::Document(recovery)) => {
            valid_retirement_recovery(recovery)
        }
        _ => false,
    }
}

fn valid_retirement_recovery(recovery: &Document) -> bool {
    int(recovery, "newer_than_ms").is_ok_and(|at| at >= 0)
        && valid_byte_array(recovery, "expected_scope", 32)
        && recovery
            .iter()
            .all(|(key, value)| match (key.as_str(), value) {
                ("newer_than_ms" | "expected_scope", _) => true,
                ("previous_token_generation" | "admitted", Bson::Null) => true,
                ("previous_token_generation", _) => {
                    int(recovery, key).is_ok_and(|value| value >= 0)
                }
                ("authorization_updated", Bson::Boolean(_)) => true,
                ("admitted", Bson::Document(admitted)) => valid_retirement_authority(admitted),
                _ => false,
            })
}

fn valid_retirement_authority(admitted: &Document) -> bool {
    valid_byte_array(admitted, "grant", 16)
        && valid_byte_array(admitted, "scope", 32)
        && int(admitted, "granted_at_ms").is_ok_and(|at| at >= 0)
        && admitted
            .iter()
            .all(|(key, value)| match (key.as_str(), value) {
                ("grant" | "scope" | "granted_at_ms", _) | ("token_generation", Bson::Null) => true,
                ("token_generation", _) => int(admitted, key).is_ok_and(|value| value >= 0),
                _ => false,
            })
}

fn valid_byte_array(row: &Document, key: &str, len: usize) -> bool {
    row.get_array(key).is_ok_and(|bytes| {
        bytes.len() == len
            && bytes.iter().all(|byte| match byte {
                Bson::Int32(value) => u8::try_from(*value).is_ok(),
                Bson::Int64(value) => u8::try_from(*value).is_ok(),
                _ => false,
            })
    })
}

fn release_token<'a>(id: &str, lifecycle: &Document, hold: &'a Document) -> Result<&'a str> {
    if hold.keys().any(|key| {
        !matches!(
            key.as_str(),
            "authority" | "runtime" | "checkpoint_epoch" | "phase" | "work"
        )
    }) {
        return Err(INVALID_HOLD);
    }
    let authority = hold.get_document("authority").map_err(|_| INVALID_HOLD)?;
    let generation = int(authority, "generation").map_err(|_| INVALID_HOLD)?;
    let operation_id = required_string(authority, "operation_id").map_err(|_| INVALID_HOLD)?;
    if generation <= 0
        || generation >= int(lifecycle, "next_authority").map_err(|_| INVALID_HOLD)?
        || operation_id != format!("sandbox-lifecycle-v1:{id}:{generation}")
        || !valid_timestamp(authority, "requested_at")
        || authority.keys().any(|key| {
            !matches!(
                key.as_str(),
                "operation_id"
                    | "generation"
                    | "requested_at"
                    | "writer_resume_generation"
                    | "writer_resume_token"
            )
        })
    {
        return Err(INVALID_HOLD);
    }
    let resume_generation = authority
        .get("writer_resume_generation")
        .map_or(Ok(0), |_| int(authority, "writer_resume_generation"))
        .map_err(|_| INVALID_HOLD)?;
    let expected = match resume_generation {
        0 => Sha256::digest(operation_id.as_bytes()),
        1.. => Sha256::digest(format!("{operation_id}:writer-hold:{resume_generation}")),
        _ => return Err(INVALID_HOLD),
    };
    let token = required_string(authority, "writer_resume_token").map_err(|_| INVALID_HOLD)?;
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
        let mut runtime = doc! {
            "runtime_id": "fixture-runtime", "runtime_version": "fixture-image", "bound_at": AT,
        };
        if resume_generation > 0 {
            runtime.extend(doc! {"boot_id": "a".repeat(32), "provision_generation": 1_i64});
        }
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

    async fn assert_refused(db: &Database, snapshot: &Document, current: &Document, error: &str) {
        let key = doc! {"_id": current.get_str("_id").unwrap()};
        let mut transaction = crate::transaction::start(db).await.unwrap();
        assert_eq!(
            release(db, &mut transaction, snapshot).await,
            Err(error),
            "{key}"
        );
        crate::transaction::commit(transaction).await.unwrap();
        let stored = db
            .collection::<Document>(SANDBOXES)
            .find_one(key.clone())
            .await
            .unwrap();
        assert_eq!(stored.as_ref(), Some(current), "{key}");
    }

    #[tokio::test]
    #[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
    async fn releases_predecessor_capture_holds_and_preserves_abandonment_evidence() {
        let db = crate::tests::fixture().await;
        let sandboxes = db.collection::<Document>(SANDBOXES);
        for (id, status, phase, generation, high_water) in [
            ("sbx_capture", "active", "capture", 0, 7_i64),
            ("sbx_retiring", "retiring", "resume_writers", 2, 9_i64),
            ("sbx_failed", "failed", "resume_writers", 2, 7_i64),
        ] {
            let mut row = predecessor(id, phase, generation);
            row.insert("status", status);
            if status == "retiring" {
                row.insert("op_fence", 12_i64);
                row.insert("op_lease", Bson::Null);
            }
            let record = row.get_document_mut("record").unwrap();
            record.insert("status", status);
            let lifecycle = record.get_document_mut("lifecycle").unwrap();
            if status == "retiring" {
                lifecycle.insert("checkpoint_epoch_high_water", high_water);
                lifecycle.insert("operation", Bson::Null);
            }
            if status == "failed" {
                let work = lifecycle
                    .get_document_mut("checkpoint_capture")
                    .unwrap()
                    .get_document_mut("work")
                    .unwrap();
                work.extend(doc! {
                    "authority_protocol": "renewed_v1",
                    "execution": {"command_timeout_seconds": 600_i64, "total_timeout_seconds": 1_800_i64, "clone_depth": 50_i32},
                    "prepared_installation_digest": "a".repeat(64),
                    "retirement_credential_recovery": {"newer_than_ms": 42_i64, "expected_scope": vec![1_i32; 32]},
                });
            }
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
            lifecycle.insert("checkpoint_epoch_high_water", high_water);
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

        assert_refused(&db, &predecessor, &current, STALE_HOLD).await;
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
    async fn compares_whole_fence_fields_before_inspecting_the_predecessor_token() {
        let db = crate::tests::fixture().await;
        let sandboxes = db.collection::<Document>(SANDBOXES);
        let lease = doc! {"op_id": "$fixture-op", "op_fence": 7_i64, "admitted_fence": 6_i64};
        for (name, original, change) in [
            (
                "outer_revision_array",
                doc! {},
                doc! {"$set": {"revision": [4_i64]}},
            ),
            (
                "inner_revision_array",
                doc! {},
                doc! {"$set": {"record.revision": [4_i64]}},
            ),
            (
                "revision_numeric_type",
                doc! {},
                doc! {"$set": {"revision": 4.0}},
            ),
            (
                "fence_array",
                doc! {"op_fence": 7_i64},
                doc! {"$set": {"op_fence": [7_i64]}},
            ),
            (
                "null_fence_array",
                doc! {"op_fence": Bson::Null},
                doc! {"$set": {"op_fence": [Bson::Null]}},
            ),
            (
                "null_fence_added",
                doc! {},
                doc! {"$set": {"op_fence": Bson::Null}},
            ),
            (
                "null_fence_removed",
                doc! {"op_fence": Bson::Null},
                doc! {"$unset": {"op_fence": ""}},
            ),
            (
                "lease_array",
                doc! {"op_lease": &lease},
                doc! {"$set": {"op_lease": [&lease]}},
            ),
            (
                "lease_fence_numeric_type",
                doc! {"op_lease": &lease},
                doc! {"$set": {"op_lease.op_fence": 7.0}},
            ),
            (
                "admitted_fence_numeric_type",
                doc! {"op_lease": &lease},
                doc! {"$set": {"op_lease.admitted_fence": 6.0}},
            ),
            (
                "work_lease_fence_numeric_type",
                doc! {},
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.lease.fence": 4.0}},
            ),
            (
                "null_lease_array",
                doc! {"op_lease": Bson::Null},
                doc! {"$set": {"op_lease": [Bson::Null]}},
            ),
            (
                "null_lease_added",
                doc! {},
                doc! {"$set": {"op_lease": Bson::Null}},
            ),
            (
                "null_lease_removed",
                doc! {"op_lease": Bson::Null},
                doc! {"$unset": {"op_lease": ""}},
            ),
        ] {
            let mut snapshot = predecessor(name, "resume_writers", 2);
            snapshot.extend(original);
            let key = doc! {"_id": name};
            sandboxes.insert_one(&snapshot).await.unwrap();
            sandboxes.update_one(key.clone(), change).await.unwrap();
            let current = sandboxes.find_one(key).await.unwrap().unwrap();
            snapshot
                .get_document_mut("record")
                .unwrap()
                .get_document_mut("lifecycle")
                .unwrap()
                .get_document_mut("checkpoint_capture")
                .unwrap()
                .get_document_mut("authority")
                .unwrap()
                .insert("writer_resume_token", "forged");
            assert_refused(&db, &snapshot, &current, STALE_HOLD).await;
        }
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
    async fn guards_parent_status_and_lifecycle_operation_in_the_release_write() {
        let db = crate::tests::fixture().await;
        let sandboxes = db.collection::<Document>(SANDBOXES);
        for (id, change) in [
            ("stored_status_changed", doc! {"status": "paused"}),
            ("record_status_changed", doc! {"record.status": "failed"}),
            (
                "operation_admitted",
                doc! {"record.lifecycle.operation": {"purpose": "pause"}},
            ),
        ] {
            let snapshot = predecessor(id, "capture", 0);
            let key = doc! {"_id": id};
            sandboxes.insert_one(&snapshot).await.unwrap();
            sandboxes
                .update_one(key.clone(), doc! {"$set": change})
                .await
                .unwrap();
            let current = sandboxes.find_one(key).await.unwrap().unwrap();
            assert_refused(&db, &snapshot, &current, STALE_HOLD).await;
        }
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
    async fn refuses_malformed_capture_holds_without_changing_checkpoint_history() {
        let db = crate::tests::fixture().await;
        let sandboxes = db.collection::<Document>(SANDBOXES);
        for (name, change) in [
            (
                "paused_parent",
                doc! {"$set": {"status": "paused", "record.status": "paused"}},
            ),
            (
                "conflicting_status",
                doc! {"$set": {"record.status": "failed"}},
            ),
            (
                "competing_lifecycle_operation",
                doc! {"$set": {"record.lifecycle.operation": {"purpose": "pause"}}},
            ),
            (
                "empty_runtimes",
                doc! {"$set": {"record.runtime": {}, "record.lifecycle.checkpoint_capture.runtime": {}}},
            ),
            (
                "missing_runtime_version",
                doc! {"$unset": {
                    "record.runtime.runtime_version": "", "record.lifecycle.checkpoint_capture.runtime.runtime_version": "",
                }},
            ),
            (
                "invalid_bound_at",
                doc! {"$set": {
                    "record.runtime.bound_at": "invalid", "record.lifecycle.checkpoint_capture.runtime.bound_at": "invalid",
                }},
            ),
            (
                "space_bound_at",
                doc! {"$set": {
                    "record.runtime.bound_at": "2026-09-05 00:30:00Z",
                    "record.lifecycle.checkpoint_capture.runtime.bound_at": "2026-09-05 00:30:00Z",
                }},
            ),
            (
                "invalid_provision_generation",
                doc! {"$set": {
                    "record.runtime.provision_generation": -1_i64, "record.lifecycle.checkpoint_capture.runtime.provision_generation": -1_i64,
                }},
            ),
            (
                "invalid_boot_id",
                doc! {"$set": {
                    "record.runtime.boot_id": "invalid", "record.lifecycle.checkpoint_capture.runtime.boot_id": "invalid",
                }},
            ),
            (
                "missing_step",
                doc! {"$unset": {"record.lifecycle.checkpoint_capture.work.step": ""}},
            ),
            (
                "wrong_step",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.step": {"kind": "none"}}},
            ),
            (
                "missing_ready_at",
                doc! {"$unset": {"record.lifecycle.checkpoint_capture.work.ready_at": ""}},
            ),
            (
                "invalid_ready_at",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.ready_at": "2026-02-30T00:30:00Z"}},
            ),
            (
                "space_ready_at",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.ready_at": "2026-09-05 00:30:00Z"}},
            ),
            (
                "leap_second_ready_at",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.ready_at": "2026-09-05T00:30:60Z"}},
            ),
            (
                "missing_attempts",
                doc! {"$unset": {"record.lifecycle.checkpoint_capture.work.attempts": ""}},
            ),
            (
                "negative_attempts",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.attempts": -1_i64}},
            ),
            (
                "out_of_range_attempts",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.attempts": i64::from(u32::MAX) + 1}},
            ),
            (
                "unknown_work_field",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.unknown": Bson::Null}},
            ),
            (
                "wrong_authority_protocol",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.authority_protocol": "unknown"}},
            ),
            (
                "non_document_execution",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.execution": "invalid"}},
            ),
            (
                "invalid_nested_execution",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.execution": {
                    "command_timeout_seconds": 600_i64, "total_timeout_seconds": 1_800_i64, "clone_depth": 50.0,
                }}},
            ),
            (
                "non_string_installation_digest",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.prepared_installation_digest": 1_i64}},
            ),
            (
                "invalid_retirement_recovery",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.work.retirement_credential_recovery": {
                    "newer_than_ms": 42_i64, "expected_scope": vec![1_i32; 31],
                }}},
            ),
            (
                "mixed_capture_id",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.capture_id": "contradictory"}},
            ),
            (
                "mixed_started_at",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.started_at": AT}},
            ),
            (
                "forged_token",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.authority.writer_resume_token": "forged"}},
            ),
            (
                "space_requested_at",
                doc! {"$set": {"record.lifecycle.checkpoint_capture.authority.requested_at": "2026-09-05 00:30:00Z"}},
            ),
            ("malformed_fence", doc! {"$set": {"op_fence": [7_i64]}}),
            ("malformed_lease", doc! {"$set": {"op_lease": [Bson::Null]}}),
            (
                "malformed_op_lease_fence",
                doc! {"$set": {"op_lease": {"op_fence": 7.0}}},
            ),
            (
                "malformed_outer_revision",
                doc! {"$set": {"revision": [4_i64]}},
            ),
            (
                "malformed_inner_revision",
                doc! {"$set": {"record.revision": [4_i64]}},
            ),
        ] {
            let key = doc! {"_id": name};
            sandboxes
                .insert_one(predecessor(name, "capture", 0))
                .await
                .unwrap();
            sandboxes.update_one(key.clone(), change).await.unwrap();
            let current = sandboxes.find_one(key).await.unwrap().unwrap();
            assert_refused(&db, &current, &current, INVALID_HOLD).await;
        }
        db.drop().await.unwrap();
    }
}

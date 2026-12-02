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
mod tests;

//! Abandon predecessor capture custody during the fenced lifecycle cutover.

use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Database,
};
use sha2::{Digest, Sha256};

use crate::capture_rules::{
    attempts_fit, capture_fence_present, capture_release_acknowledged, capture_write,
    expected_release_token, fence_field, may_abandon_capture, nonnegative_timestamp,
    release_work_lease_valid, resume_generation_plan, valid_admitted_fence,
    valid_capture_operation_fence, valid_capture_work_step, valid_release_authority_generation,
    valid_release_revision, FenceField, ReleaseObservations, ResumeGeneration,
    CAPTURE_FENCE_CHANGED,
};
use crate::{database_error, Result};

use crate::capture_validation::{
    capture_grant_fields_valid, capture_keys_known, capture_nonempty_text,
    capture_recovery_fields_valid, capture_retirement_array_budget, capture_runtime_generation,
    capture_runtime_texts_valid, capture_timestamp_shape, plan_capture_boot,
    plan_capture_work_field, valid_capture_execution, valid_capture_retirement_grant,
    valid_capture_retirement_scope, CaptureBoot, CaptureBootPlan, CaptureFieldValue, CaptureKeySet,
    CaptureWorkField,
};

use super::convergence::{int, optional_document, required_string, SANDBOXES};

const HOLD: &str = "record.lifecycle.checkpoint_capture";
const OUTCOME: &str = "checkpoint_capture_outcome";
const EPOCH: &str = "record.lifecycle.checkpoint_epoch_high_water";
const INVALID_HOLD: &str = "invalid predecessor checkpoint capture hold";
const STALE_HOLD: &str = CAPTURE_FENCE_CHANGED;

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
    capture_fence_present(current_fence.as_ref())?;

    let revision = int(row, "revision").map_err(|_| INVALID_HOLD)?;
    if !valid_release_revision(revision, int(record, "revision").ok()) {
        return Err(INVALID_HOLD);
    }
    if !matches!(row.get("op_fence"), None | Some(Bson::Null))
        && !valid_capture_operation_fence(int(row, "op_fence").map_err(|_| INVALID_HOLD)?)
    {
        return Err(INVALID_HOLD);
    }
    if let Some(lease) = optional_document(row, "op_lease").map_err(|_| INVALID_HOLD)? {
        let fence = int(lease, "op_fence").map_err(|_| INVALID_HOLD)?;
        let admitted = if !matches!(lease.get("admitted_fence"), None | Some(Bson::Null)) {
            Some(int(lease, "admitted_fence").map_err(|_| INVALID_HOLD)?)
        } else {
            None
        };
        if !valid_admitted_fence(fence, admitted) {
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
    if !may_abandon_capture(ReleaseObservations {
        row_id: id,
        record_id: record.get_str("id").ok(),
        row_status: status,
        record_status: record.get_str("status").ok(),
        lifecycle_operation_present: !matches!(lifecycle.get("operation"), None | Some(Bson::Null)),
        capture_phase: hold.get_str("phase").ok(),
        epoch,
        high_water,
    }) || record.get_document("runtime").ok() != Some(runtime)
    {
        return Err(INVALID_HOLD);
    }
    let capture_id = release_token(id, lifecycle, hold)?;
    let write = capture_write(revision, epoch, high_water).ok_or(INVALID_HOLD)?;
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
            "revision": write.revision,
            "record.revision": write.revision,
            (EPOCH): write.epoch,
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
    if !capture_release_acknowledged(result.modified_count) {
        return Err(STALE_HOLD);
    }
    Ok(())
}

// Query predicates can match array elements. Compare the field itself and its
// BSON type, including when the snapshot has no field at all.
// formal: core — Select the exact present value or a missing-field fence before building the BSON expression. | capture_rules::fence_field
fn same_value(path: &str, value: Option<&Bson>) -> Document {
    match fence_field(path, value) {
        FenceField::Missing { path } => doc! {"$eq": [{"$type": path}, "missing"]},
        FenceField::Equal { path, value } => {
            let expected = doc! {"$literal": value};
            doc! {"$and": [
                {"$eq": [{"$type": path}, {"$type": &expected}]},
                {"$eq": [path, &expected]},
            ]}
        }
    }
}

// formal: core — Check the exact timestamp bytes, then decode it with the BSON parser and check the epoch. | capture_validation::capture_timestamp_shape
fn valid_timestamp(row: &Document, key: &str) -> bool {
    row.get_str(key).is_ok_and(|value| {
        capture_timestamp_shape(value.as_bytes())
            && nonnegative_timestamp(
                DateTime::parse_rfc3339_str(value)
                    .ok()
                    .map(|at| at.timestamp_millis()),
            )
    })
}

// formal: core — Validate both runtime identity fields and every retained key. | BSON and timestamp decoding | Supply the original decoded fields to the capture rules. | capture_validation::capture_keys_known
fn validate_runtime(runtime: &Document) -> Result<()> {
    let generation = match runtime.get("provision_generation") {
        None | Some(Bson::Null) => None,
        Some(_) => Some(int(runtime, "provision_generation").map_err(|_| INVALID_HOLD)?),
    };
    let boot = match runtime.get("boot_id") {
        None | Some(Bson::Null) => CaptureBoot::Absent,
        Some(Bson::String(text)) => CaptureBoot::Text(text),
        _ => CaptureBoot::Invalid,
    };
    let valid_boot_id = match plan_capture_boot(boot, generation) {
        CaptureBootPlan::Accept => true,
        CaptureBootPlan::Check(text) => crate::release::is_lower_hex(text.as_bytes(), 32),
        CaptureBootPlan::Refuse => false,
    };
    let identity =
        ["runtime_id", "runtime_version"].map(|key| runtime.get_str(key).ok().map(str::trim));
    let has_runtime_identity = capture_runtime_texts_valid(&identity);
    if !has_runtime_identity
        || !valid_timestamp(runtime, "bound_at")
        || !capture_runtime_generation(generation)
        || !valid_boot_id
        || !capture_keys_known(
            &runtime.keys().map(String::as_str).collect::<Vec<_>>(),
            CaptureKeySet::Runtime,
        )
    {
        return Err(INVALID_HOLD);
    }
    Ok(())
}

fn validate_work(work: &Document) -> Result<()> {
    let step = work.get_document("step").map_err(|_| INVALID_HOLD)?;
    let next_fence = int(work, "next_fence").map_err(|_| INVALID_HOLD)?;
    let attempts = int(work, "attempts").map_err(|_| INVALID_HOLD)?;
    if !valid_capture_work_step(step.len(), step.get_str("kind").ok(), next_fence)
        || !valid_timestamp(work, "ready_at")
        || !attempts_fit(attempts)
        || !work.iter().all(|(key, value)| valid_work_field(key, value))
    {
        return Err(INVALID_HOLD);
    }
    if let Some(lease) = optional_document(work, "lease").map_err(|_| INVALID_HOLD)? {
        let fence = int(lease, "fence").map_err(|_| INVALID_HOLD)?;
        if !release_work_lease_valid(lease.len(), fence, next_fence)
            || !capture_nonempty_text(lease.get_str("holder").ok().map(str::trim))
            || !valid_timestamp(lease, "expires_at")
        {
            return Err(INVALID_HOLD);
        }
    }
    Ok(())
}

// formal: core — Judge stored work field names and BSON variants before validating any nested evidence. | capture_validation::plan_capture_work_field
fn valid_work_field(key: &str, value: &Bson) -> bool {
    match plan_capture_work_field(key, capture_field_value(value)) {
        CaptureWorkField::Accept => true,
        CaptureWorkField::Execution(execution) => valid_capture_execution(
            execution.len(),
            int(execution, "command_timeout_seconds").ok(),
            int(execution, "total_timeout_seconds").ok(),
            int(execution, "clone_depth").ok(),
        ),
        CaptureWorkField::Recovery(recovery) => valid_retirement_recovery(recovery),
        CaptureWorkField::Refuse => false,
    }
}

// formal: core — Check the typed recovery scope and classify every stored evidence field. | capture_validation::capture_recovery_fields_valid
fn valid_retirement_recovery(recovery: &Document) -> bool {
    valid_capture_retirement_scope(
        capture_bytes(recovery, "expected_scope").as_deref(),
        int(recovery, "newer_than_ms").ok(),
    ) && capture_recovery_fields_valid(
        &recovery
            .iter()
            .map(|(key, value)| (key.as_str(), capture_field_value(value)))
            .collect::<Vec<_>>(),
        valid_retirement_authority,
    )
}

// formal: core — Validate the grant, scope, timestamp and all retained authority fields. | capture_validation::capture_grant_fields_valid
fn valid_retirement_authority(admitted: &Document) -> bool {
    valid_capture_retirement_grant(
        capture_bytes(admitted, "grant").as_deref(),
        capture_bytes(admitted, "scope").as_deref(),
        int(admitted, "granted_at_ms").ok(),
    ) && capture_grant_fields_valid(
        &admitted
            .iter()
            .map(|(key, value)| (key.as_str(), capture_field_value(value)))
            .collect::<Vec<_>>(),
    )
}

// formal: no decision — Project a driver's tagged value into its corresponding field observation.
fn capture_field_value(value: &Bson) -> CaptureFieldValue<'_, &Document> {
    match value {
        Bson::Null => CaptureFieldValue::Null,
        Bson::String(text) => CaptureFieldValue::Text(text),
        Bson::Int32(number) => CaptureFieldValue::Number(i64::from(*number)),
        Bson::Int64(number) => CaptureFieldValue::Number(*number),
        Bson::Boolean(_) => CaptureFieldValue::Boolean,
        Bson::Document(document) => CaptureFieldValue::Document(document),
        _ => CaptureFieldValue::Other,
    }
}

// formal: core — Bound the typed integer observation before collecting it. | capture_validation::capture_retirement_array_budget
fn capture_bytes(row: &Document, key: &str) -> Option<Vec<Option<i64>>> {
    row.get_array(key)
        .ok()
        .filter(|bytes| capture_retirement_array_budget(bytes.len()))
        .map(|bytes| {
            bytes
                .iter()
                .map(|byte| match capture_field_value(byte) {
                    CaptureFieldValue::Number(number) => Some(number),
                    _ => None,
                })
                .collect()
        })
}

// formal: core — Guard the release token with the original retained key lists and authority evidence. | BSON, timestamps and token encoding | Pass every original hold and authority key to the list check. | capture_validation::capture_keys_known
fn release_token<'a>(id: &str, lifecycle: &Document, hold: &'a Document) -> Result<&'a str> {
    if !capture_keys_known(
        &hold.keys().map(String::as_str).collect::<Vec<_>>(),
        CaptureKeySet::Hold,
    ) {
        return Err(INVALID_HOLD);
    }
    let authority = hold.get_document("authority").map_err(|_| INVALID_HOLD)?;
    let generation = int(authority, "generation").map_err(|_| INVALID_HOLD)?;
    let operation_id = required_string(authority, "operation_id").map_err(|_| INVALID_HOLD)?;
    if !valid_release_authority_generation(generation, int(lifecycle, "next_authority").ok())
        || operation_id != format!("sandbox-lifecycle-v1:{id}:{generation}")
        || !valid_timestamp(authority, "requested_at")
        || !capture_keys_known(
            &authority.keys().map(String::as_str).collect::<Vec<_>>(),
            CaptureKeySet::Authority,
        )
    {
        return Err(INVALID_HOLD);
    }
    let resume_generation = authority
        .get("writer_resume_generation")
        .map_or(Ok(0), |_| int(authority, "writer_resume_generation"))
        .map_err(|_| INVALID_HOLD)?;
    let expected = match resume_generation_plan(resume_generation) {
        ResumeGeneration::Initial => Sha256::digest(operation_id.as_bytes()),
        ResumeGeneration::Continuation(resume_generation) => {
            Sha256::digest(format!("{operation_id}:writer-hold:{resume_generation}"))
        }
        ResumeGeneration::Invalid => return Err(INVALID_HOLD),
    };
    let token = required_string(authority, "writer_resume_token").map_err(|_| INVALID_HOLD)?;
    if !expected_release_token(token, &format!("{expected:x}")) {
        return Err(INVALID_HOLD);
    }
    Ok(token)
}

#[cfg(test)]
mod tests;

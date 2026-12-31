//! Abandon predecessor capture custody during the fenced lifecycle cutover.

use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Database,
};
use sha2::{Digest, Sha256};

use crate::capture_custody::{
    capture_counter_default, capture_fence_fields, capture_operation_identity,
    capture_operation_lease_fields, capture_operation_present, capture_optional_int,
    capture_outcome, capture_parent_fields, capture_runtime_matches, capture_token_seed,
    capture_work_lease_field, CaptureFenceFields, CaptureIntField, CaptureParentFields,
    CaptureRuntime, CaptureScalar, CaptureTokenSeed,
};
use crate::capture_rules::{
    attempts_fit, capture_fence_present, capture_release_acknowledged, capture_write,
    expected_release_token, may_abandon_capture, nonnegative_timestamp, release_work_lease_valid,
    valid_admitted_fence, valid_capture_operation_fence, valid_capture_work_step,
    valid_release_authority_generation, valid_release_revision, FenceField, ReleaseObservations,
    CAPTURE_FENCE_CHANGED,
};
use crate::{database_error, Result};

use crate::capture_validation::{
    capture_nonempty_text, capture_retirement_array_budget, capture_runtime_generation,
    capture_timestamp_shape, plan_capture_boot, plan_capture_recovery_field,
    plan_capture_work_field, valid_capture_authority_key, valid_capture_execution,
    valid_capture_grant_field, valid_capture_hold_key, valid_capture_retirement_grant,
    valid_capture_retirement_scope, valid_capture_runtime_field, CaptureBoot, CaptureBootPlan,
    CaptureFieldValue, CaptureRecoveryField, CaptureWorkField,
};

use super::convergence::{int, optional_document, required_string, SANDBOXES};

const HOLD: &str = "record.lifecycle.checkpoint_capture";
const OUTCOME: &str = "checkpoint_capture_outcome";
const EPOCH: &str = "record.lifecycle.checkpoint_epoch_high_water";
const INVALID_HOLD: &str = "invalid predecessor checkpoint capture hold";
const STALE_HOLD: &str = CAPTURE_FENCE_CHANGED;

/// Called with the predecessor row from the runner's fenced transaction.
// formal: core — Observe the fenced predecessor and encode the checked release and outcome plans. | capture_custody::capture_fence_fields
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
    let fields = capture_fence_fields(CaptureFenceFields {
        revision: row.get("revision"),
        record_revision: record.get("revision"),
        operation_fence: row.get("op_fence"),
        operation_lease: row.get("op_lease"),
        next_work_fence: work.get("next_fence"),
        work_lease: work.get("lease"),
    });
    let mut fence_matches: Vec<_> = fields.into_iter().map(fence_expression).collect();
    // MongoDB can equate unlike numeric types within otherwise equal documents.
    let operation_lease = row
        .get_document("op_lease")
        .ok()
        .map(|lease| (lease.get("op_fence"), lease.get("admitted_fence")));
    if let Some(fields) = capture_operation_lease_fields(operation_lease) {
        fence_matches.extend(fields.into_iter().map(fence_expression));
    }
    if let Some(field) = capture_work_lease_field(
        work.get_document("lease")
            .ok()
            .map(|lease| lease.get("fence")),
    ) {
        fence_matches.push(fence_expression(field));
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
    match capture_optional_int(capture_scalar(row.get("op_fence"))) {
        CaptureIntField::Missing => {}
        CaptureIntField::Value(fence) if valid_capture_operation_fence(fence) => {}
        _ => return Err(INVALID_HOLD),
    }
    if let Some(lease) = optional_document(row, "op_lease").map_err(|_| INVALID_HOLD)? {
        let fence = int(lease, "op_fence").map_err(|_| INVALID_HOLD)?;
        let admitted = match capture_optional_int(capture_scalar(lease.get("admitted_fence"))) {
            CaptureIntField::Missing => None,
            CaptureIntField::Value(admitted) => Some(admitted),
            CaptureIntField::Invalid => return Err(INVALID_HOLD),
        };
        if !valid_admitted_fence(fence, admitted) {
            return Err(INVALID_HOLD);
        }
    }

    let runtime = hold.get_document("runtime").map_err(|_| INVALID_HOLD)?;
    // Validate the held shape before comparing its scalar fields with the current runtime.
    validate_runtime(runtime)?;
    validate_work(work)?;
    let epoch = int(hold, "checkpoint_epoch").map_err(|_| INVALID_HOLD)?;
    let high_water =
        capture_counter_default(capture_scalar(lifecycle.get("checkpoint_epoch_high_water")))
            .ok_or(INVALID_HOLD)?;
    let status = required_string(row, "status").map_err(|_| INVALID_HOLD)?;
    if !may_abandon_capture(ReleaseObservations {
        row_id: id,
        record_id: record.get_str("id").ok(),
        row_status: status,
        record_status: record.get_str("status").ok(),
        lifecycle_operation_present: capture_operation_present(capture_scalar(
            lifecycle.get("operation"),
        )),
        capture_phase: hold.get_str("phase").ok(),
        epoch,
        high_water,
    }) || !capture_runtime_matches(
        record
            .get_document("runtime")
            .ok()
            .map(capture_runtime)
            .as_ref(),
        capture_runtime(runtime),
    ) {
        return Err(INVALID_HOLD);
    }
    let capture_id = release_token(id, lifecycle, hold)?;
    let write = capture_write(revision, epoch, high_water).ok_or(INVALID_HOLD)?;
    let parents: Vec<_> = capture_parent_fields(CaptureParentFields {
        identity: record.get("id"),
        status: row.get("status"),
        embedded_status: record.get("status"),
        runtime: record.get("runtime"),
        lifecycle_operation: lifecycle.get("operation"),
        next_authority: lifecycle.get("next_authority"),
        epoch_high_water: lifecycle.get("checkpoint_epoch_high_water"),
        hold: lifecycle.get("checkpoint_capture"),
    })
    .into_iter()
    .map(fence_expression)
    .collect();
    let filter = doc! {"$and": [fences, doc! {
        "$expr": {"$and": parents},
        (OUTCOME): {"$exists": false},
    }]};
    let outcome = capture_outcome(write, capture_id, DateTime::now(), hold);
    let change = doc! {
        "$set": {
            "revision": outcome.revision,
            "record.revision": outcome.revision,
            (EPOCH): outcome.epoch,
            (OUTCOME): {
                "outcome": outcome.category,
                "capture_id": outcome.capture_id,
                "abandoned_at": outcome.abandoned_at,
                "predecessor": outcome.predecessor,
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
// formal: no decision — Encode the proved fence instruction as a typed BSON expression.
fn fence_expression(field: FenceField<'_, &Bson>) -> Document {
    match field {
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

// formal: no decision — Preserve the BSON variant and the value used by runtime custody.
fn capture_scalar(observed: Option<&Bson>) -> CaptureScalar<'_> {
    match observed {
        None => CaptureScalar::Missing,
        Some(Bson::Null) => CaptureScalar::Null,
        Some(Bson::Int32(number)) => CaptureScalar::Int32(*number),
        Some(Bson::Int64(number)) => CaptureScalar::Int64(*number),
        Some(Bson::String(text)) => CaptureScalar::Text(text),
        _ => CaptureScalar::Other,
    }
}

// formal: no decision — Project the same typed fields from either custody document.
fn capture_runtime(runtime: &Document) -> CaptureRuntime<'_> {
    CaptureRuntime {
        total_fields: runtime.len(),
        id: capture_scalar(runtime.get("runtime_id")),
        version: capture_scalar(runtime.get("runtime_version")),
        bound_at: capture_scalar(runtime.get("bound_at")),
        generation: capture_scalar(runtime.get("provision_generation")),
        boot: capture_scalar(runtime.get("boot_id")),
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

fn validate_runtime(runtime: &Document) -> Result<()> {
    let generation = match capture_optional_int(capture_scalar(runtime.get("provision_generation")))
    {
        CaptureIntField::Missing => None,
        CaptureIntField::Value(generation) => Some(generation),
        CaptureIntField::Invalid => return Err(INVALID_HOLD),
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
    let has_runtime_identity = ["runtime_id", "runtime_version"]
        .into_iter()
        .all(|key| capture_nonempty_text(runtime.get_str(key).ok().map(str::trim)));
    if !has_runtime_identity
        || !valid_timestamp(runtime, "bound_at")
        || !capture_runtime_generation(generation)
        || !valid_boot_id
        || !runtime.keys().all(|key| valid_capture_runtime_field(key))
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

// formal: core — Check the typed recovery scope and classify each stored evidence field. | capture_validation::valid_capture_retirement_scope
fn valid_retirement_recovery(recovery: &Document) -> bool {
    valid_capture_retirement_scope(
        capture_bytes(recovery, "expected_scope").as_deref(),
        int(recovery, "newer_than_ms").ok(),
    ) && recovery.iter().all(|(key, value)| {
        match plan_capture_recovery_field(key, capture_field_value(value)) {
            CaptureRecoveryField::Accept => true,
            CaptureRecoveryField::VerifyAuthority(admitted) => valid_retirement_authority(admitted),
            CaptureRecoveryField::Refuse => false,
        }
    })
}

// formal: core — Validate the grant, scope, timestamp and the allowed authority fields. | capture_validation::valid_capture_retirement_grant
fn valid_retirement_authority(admitted: &Document) -> bool {
    valid_capture_retirement_grant(
        capture_bytes(admitted, "grant").as_deref(),
        capture_bytes(admitted, "scope").as_deref(),
        int(admitted, "granted_at_ms").ok(),
    ) && admitted
        .iter()
        .all(|(key, value)| valid_capture_grant_field(key, capture_field_value(value)))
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

fn release_token<'a>(id: &str, lifecycle: &Document, hold: &'a Document) -> Result<&'a str> {
    if !hold.keys().all(|key| valid_capture_hold_key(key)) {
        return Err(INVALID_HOLD);
    }
    let authority = hold.get_document("authority").map_err(|_| INVALID_HOLD)?;
    let generation = int(authority, "generation").map_err(|_| INVALID_HOLD)?;
    let operation_id = required_string(authority, "operation_id").map_err(|_| INVALID_HOLD)?;
    if !valid_release_authority_generation(generation, int(lifecycle, "next_authority").ok())
        || !capture_operation_identity(
            operation_id,
            &format!("sandbox-lifecycle-v1:{id}:{generation}"),
        )
        || !valid_timestamp(authority, "requested_at")
        || !authority.keys().all(|key| valid_capture_authority_key(key))
    {
        return Err(INVALID_HOLD);
    }
    let resume_generation =
        capture_counter_default(capture_scalar(authority.get("writer_resume_generation")))
            .ok_or(INVALID_HOLD)?;
    let expected = match capture_token_seed(operation_id, resume_generation) {
        CaptureTokenSeed::Raw(operation) => Sha256::digest(operation.as_bytes()),
        CaptureTokenSeed::Continuation {
            operation,
            qualifier,
            generation,
        } => Sha256::digest(format!("{operation}:{qualifier}:{generation}")),
        CaptureTokenSeed::Invalid => return Err(INVALID_HOLD),
    };
    let token = required_string(authority, "writer_resume_token").map_err(|_| INVALID_HOLD)?;
    if !expected_release_token(token, &format!("{expected:x}")) {
        return Err(INVALID_HOLD);
    }
    Ok(token)
}

#[cfg(test)]
mod tests;

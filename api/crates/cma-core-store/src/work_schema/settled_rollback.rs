//! Fail-closed detection of legacy Cand13.2 settled rollback rows whose failed
//! runtime update request lacks a persisted `failed_at` timestamp.

use crate::stored_value::{self, boolean, integer, readable, text, StoredNull};
use cma_kit_mongo::integer::unsigned_value;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{Bson, Document};

pub mod finality;
pub mod rules;
use finality::{lease_confirms_rollback, sandbox_eligible, RollbackFinality};
use rules::{
    receipt_bounds, receipt_integer, receipt_operation, receipt_runtime_matches,
    target_binding_matches, unfinished_failed_request, RollbackReceiptRuntime, RollbackTarget,
};

// formal: core — Classify the persisted legacy rollback. | BSON Document and legacy Sandbox | Keep the original receipt, bounds, target and custody order. Use stored_value::rules::readable for malformed fields and preserve the terminal receipt refusal. | work_schema::settled_rollback::finality::lease_confirms_rollback
pub fn is_settled_rollback_update(
    sandbox: &Sandbox,
    document: &Document,
) -> Result<bool, SandboxStoreError> {
    if !sandbox_eligible(
        sandbox.status,
        sandbox.in_flight_operation().is_some(),
        sandbox.pending_followup_update().is_some(),
    ) {
        return Ok(false);
    }
    let Some(request) = sandbox.runtime_update_request() else {
        return Ok(false);
    };
    if !unfinished_failed_request(
        request.started_at.is_some(),
        request.completed_at.is_some(),
        request.failed_at.is_some(),
        request.failure.is_some(),
        request.retained_transition.is_some(),
    ) {
        return Ok(false);
    }
    let (Some(runtime), Some(lease)) = (
        sandbox.retained_runtime_binding(),
        sandbox.operation_lease(),
    ) else {
        return Ok(false);
    };
    let corrupt = || SandboxStoreError::Corrupt("invalid settled rollback receipt".into());
    let Some(result) = readable(
        stored_value::document(
            document.get("op_image_update_result"),
            StoredNull::IsMalformed,
        ),
        corrupt(),
    )?
    else {
        return Ok(false);
    };
    let Some(operation_id) = receipt_operation(
        readable(
            boolean(result.get("rollback"), StoredNull::IsMalformed),
            corrupt(),
        )?,
        readable(
            text(result.get("request_id"), StoredNull::IsMalformed),
            corrupt(),
        )?,
        readable(
            text(result.get("operation_id"), StoredNull::IsMalformed),
            corrupt(),
        )?,
        readable(
            text(result.get("receipt_sha256"), StoredNull::IsMalformed),
            corrupt(),
        )?
        .map(str::as_bytes),
    ) else {
        return Ok(false);
    };
    let Some(bounds) = receipt_bounds(
        readable(
            integer(result.get("rollback_deadline_at_ms"), StoredNull::IsAbsent),
            corrupt(),
        )?,
        readable(
            integer(result.get("target_deadline_at_ms"), StoredNull::IsMalformed),
            corrupt(),
        )?,
        bson_u64(result, "write_fence")?,
        bson_u64(result, "origin_fence")?,
        bson_u64(result, "generation")?,
    ) else {
        return Ok(false);
    };
    if !receipt_runtime_matches(
        RollbackReceiptRuntime {
            target_image: readable(
                text(result.get("target_image"), StoredNull::IsMalformed),
                corrupt(),
            )?,
            original_image: readable(
                text(result.get("original_image"), StoredNull::IsMalformed),
                corrupt(),
            )?,
            actual_image: readable(
                text(result.get("actual_image"), StoredNull::IsMalformed),
                corrupt(),
            )?,
            runtime_id: readable(
                text(result.get("runtime_id"), StoredNull::IsMalformed),
                corrupt(),
            )?,
        },
        request.target_version.as_str(),
        runtime.runtime_version.as_str(),
        runtime.runtime_id.as_str(),
    ) {
        return Ok(false);
    }
    let Some(target) = readable(
        stored_value::document(
            document.get("op_image_update_target"),
            StoredNull::IsMalformed,
        ),
        corrupt(),
    )?
    else {
        return Ok(false);
    };
    if !target_binding_matches(
        RollbackTarget {
            operation_id: readable(
                text(target.get("operation_id"), StoredNull::IsMalformed),
                corrupt(),
            )?,
            origin_fence: bson_u64(target, "origin_fence")?,
            target_image: readable(
                text(target.get("target_image"), StoredNull::IsMalformed),
                corrupt(),
            )?,
        },
        operation_id,
        bounds.origin_fence,
        request.target_version.as_str(),
    ) {
        return Ok(false);
    }
    let terminal_fence = super::sandbox_terminal_receipt_fence(document)?;
    let Some(committed_phase) = readable(
        text(document.get("op_committed_phase"), StoredNull::IsMalformed),
        corrupt(),
    )?
    else {
        return Ok(false);
    };
    let boot_id = match result.get("boot_id") {
        None | Some(Bson::Null) => Some(None),
        Some(Bson::String(value)) => Some(Some(value.as_str())),
        Some(_) => None,
    };
    Ok(lease_confirms_rollback(
        &lease.observe(),
        RollbackFinality {
            operation: operation_id,
            committed_phase,
            boot_id,
            bounds,
        },
        terminal_fence,
        runtime.boot_id.as_deref(),
        sandbox.lifecycle.runtime_generation_high_water,
    ))
}

// formal: core — Read a rollback fence or generation in either BSON integer width. | BSON Document | Propagate a malformed field, then apply cma_kit_mongo::integer::unsigned_value to the signed value. | stored_value::rules::readable
fn bson_u64(document: &Document, key: &str) -> Result<Option<u64>, SandboxStoreError> {
    let signed = readable(
        integer(document.get(key), StoredNull::IsMalformed),
        SandboxStoreError::Corrupt("invalid settled rollback receipt".into()),
    )?;
    Ok(signed.and_then(unsigned_value))
}

// formal: core — Decode either stored BSON integer width. | BSON Document | Supply the two typed projections of the same field. | work_schema::settled_rollback::rules::receipt_integer
pub(super) fn bson_i64(document: &Document, key: &str) -> Option<i64> {
    receipt_integer(document.get_i64(key).ok(), document.get_i32(key).ok())
}

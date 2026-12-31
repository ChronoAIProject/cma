//! Fail-closed detection of legacy Cand13.2 settled rollback rows whose failed
//! runtime update request lacks a persisted `failed_at` timestamp.

use cma_kit_mongo::integer::unsigned_value;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{Bson, Document};

pub mod finality;
pub mod rules;
use finality::{lease_confirms_rollback, sandbox_eligible, RollbackFinality};
use rules::{
    receipt_bounds, receipt_integer, receipt_operation, receipt_runtime_matches,
    target_binding_matches, unfinished_failed_request, RollbackReceiptRuntime, RollbackTarget,
};

// formal: core — Classify the persisted legacy rollback. | BSON Document and legacy Sandbox | Project the stored receipt into the request, identity and bounds rules and pass the retained custody to the finality rule. | work_schema::settled_rollback::finality::lease_confirms_rollback
pub fn is_settled_rollback_update(sandbox: &Sandbox, document: &Document) -> bool {
    if !sandbox_eligible(
        sandbox.status,
        sandbox.in_flight_operation().is_some(),
        sandbox.pending_followup_update().is_some(),
    ) {
        return false;
    }
    let Some(request) = sandbox.runtime_update_request() else {
        return false;
    };
    if !unfinished_failed_request(
        request.started_at.is_some(),
        request.completed_at.is_some(),
        request.failed_at.is_some(),
        request.failure.is_some(),
        request.retained_transition.is_some(),
    ) {
        return false;
    }
    let (Some(runtime), Some(lease)) = (
        sandbox.retained_runtime_binding(),
        sandbox.operation_lease(),
    ) else {
        return false;
    };
    let Ok(result) = document.get_document("op_image_update_result") else {
        return false;
    };
    let Some(operation_id) = receipt_operation(
        result.get_bool("rollback").ok(),
        result.get_str("request_id").ok(),
        result.get_str("operation_id").ok(),
        result.get_str("receipt_sha256").ok().map(str::as_bytes),
    ) else {
        return false;
    };
    let Some(bounds) = receipt_bounds(
        bson_i64(result, "rollback_deadline_at_ms"),
        bson_i64(result, "target_deadline_at_ms"),
        bson_u64(result, "write_fence"),
        bson_u64(result, "origin_fence"),
        bson_u64(result, "generation"),
    ) else {
        return false;
    };
    if !receipt_runtime_matches(
        RollbackReceiptRuntime {
            target_image: result.get_str("target_image").ok(),
            original_image: result.get_str("original_image").ok(),
            actual_image: result.get_str("actual_image").ok(),
            runtime_id: result.get_str("runtime_id").ok(),
        },
        request.target_version.as_str(),
        runtime.runtime_version.as_str(),
        runtime.runtime_id.as_str(),
    ) {
        return false;
    }
    let Ok(target) = document.get_document("op_image_update_target") else {
        return false;
    };
    if !target_binding_matches(
        RollbackTarget {
            operation_id: target.get_str("operation_id").ok(),
            origin_fence: bson_u64(target, "origin_fence"),
            target_image: target.get_str("target_image").ok(),
        },
        operation_id,
        bounds.origin_fence,
        request.target_version.as_str(),
    ) {
        return false;
    }
    let terminal_fence = super::sandbox_terminal_receipt_fence(document)
        .ok()
        .flatten();
    let Ok(committed_phase) = document.get_str("op_committed_phase") else {
        return false;
    };
    let boot_id = match result.get("boot_id") {
        None | Some(Bson::Null) => Some(None),
        Some(Bson::String(value)) => Some(Some(value.as_str())),
        Some(_) => None,
    };
    lease_confirms_rollback(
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
    )
}

// formal: blocked — Project the two supported BSON integer representations. | BSON Document | cma_kit_mongo::integer::unsigned_value refuses negative fields. | settled_rollback_finality::stored_rollback_receipt_binds_the_runtime_and_lease
fn bson_u64(document: &Document, key: &str) -> Option<u64> {
    unsigned_value(bson_i64(document, key)?)
}

// formal: core — Decode either stored BSON integer width. | BSON Document | Supply the two typed projections of the same field. | work_schema::settled_rollback::rules::receipt_integer
pub(super) fn bson_i64(document: &Document, key: &str) -> Option<i64> {
    receipt_integer(document.get_i64(key).ok(), document.get_i32(key).ok())
}

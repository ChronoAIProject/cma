//! Fail-closed detection of legacy Cand13.2 settled rollback rows whose failed
//! runtime update request lacks a persisted `failed_at` timestamp.

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use mongodb::bson::{Bson, Document};

pub(super) fn is_settled_rollback_update(sandbox: &Sandbox, document: &Document) -> bool {
    if !matches!(
        sandbox.status,
        SandboxStatus::Active | SandboxStatus::Paused
    ) || sandbox.in_flight_operation().is_some()
        || sandbox.pending_followup_update().is_some()
    {
        return false;
    }
    let Some(request) = sandbox.runtime_update_request() else {
        return false;
    };
    if request.started_at.is_none()
        || request.is_terminal()
        || request.failure.is_none()
        || request.retained_transition.is_some()
    {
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
    if result.get_bool("rollback").ok() != Some(true) {
        return false;
    }
    let Ok(request_id) = result.get_str("request_id") else {
        return false;
    };
    let Ok(operation_id) = result.get_str("operation_id") else {
        return false;
    };
    let Ok(receipt_sha256) = result.get_str("receipt_sha256") else {
        return false;
    };
    if request_id.is_empty() || operation_id.is_empty() || !valid_hex_64(receipt_sha256) {
        return false;
    }
    if bson_i64(result, "rollback_deadline_at_ms").is_none() {
        return false;
    }
    let Some(target_deadline_at_ms) = bson_i64(result, "target_deadline_at_ms") else {
        return false;
    };
    let Some(write_fence) = bson_u64(result, "write_fence").filter(|fence| *fence >= 1) else {
        return false;
    };
    let Some(origin_fence) =
        bson_u64(result, "origin_fence").filter(|fence| (1..=write_fence).contains(fence))
    else {
        return false;
    };
    let Some(generation) = bson_u64(result, "generation").filter(|value| *value >= 1) else {
        return false;
    };
    if result.get_str("target_image").ok() != Some(request.target_version.as_str())
        || result.get_str("original_image").ok() != Some(runtime.runtime_version.as_str())
        || result.get_str("actual_image").ok() != Some(runtime.runtime_version.as_str())
        || result.get_str("runtime_id").ok() != Some(runtime.runtime_id.as_str())
    {
        return false;
    }
    let Ok(target) = document.get_document("op_image_update_target") else {
        return false;
    };
    if target.get_str("operation_id").ok() != Some(operation_id)
        || bson_u64(target, "origin_fence") != Some(origin_fence)
        || target.get_str("target_image").ok() != Some(request.target_version.as_str())
    {
        return false;
    }
    let Ok(lease_fence) = i64::try_from(lease.op_fence) else {
        return false;
    };
    if super::sandbox_terminal_receipt_fence(document).ok() != Some(Some(lease_fence)) {
        return false;
    }
    let Ok(committed_phase) = document.get_str("op_committed_phase") else {
        return false;
    };
    if lease.op_kind == MajorOpKind::UpdateSandboxImage {
        lease.phase == OpExecPhase::FencingRollback
            && committed_phase == "fencing_rollback"
            && operation_id == lease.op_id
            && write_fence == lease.op_fence
            && origin_fence == lease.originating_fence()
            && target_deadline_at_ms == lease.deadline_at_ms
            && bson_opt_str(result, "boot_id") == Some(runtime.boot_id.as_deref())
            && generation == sandbox.lifecycle.runtime_generation_high_water
    } else {
        lease.op_fence > write_fence
            && committed_phase == phase_str(lease.phase)
            && generation <= sandbox.lifecycle.runtime_generation_high_water
    }
}

fn bson_u64(document: &Document, key: &str) -> Option<u64> {
    match document.get(key) {
        Some(Bson::Int64(value)) => u64::try_from(*value).ok(),
        Some(Bson::Int32(value)) => u64::try_from(*value).ok(),
        _ => None,
    }
}

fn bson_i64(document: &Document, key: &str) -> Option<i64> {
    match document.get(key) {
        Some(Bson::Int64(value)) => Some(*value),
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        _ => None,
    }
}

fn bson_opt_str<'a>(document: &'a Document, key: &str) -> Option<Option<&'a str>> {
    match document.get(key) {
        None | Some(Bson::Null) => Some(None),
        Some(Bson::String(value)) => Some(Some(value.as_str())),
        Some(_) => None,
    }
}

fn valid_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

const fn phase_str(phase: OpExecPhase) -> &'static str {
    match phase {
        OpExecPhase::Executing => "executing",
        OpExecPhase::FencingRollback => "fencing_rollback",
    }
}

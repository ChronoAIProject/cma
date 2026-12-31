use cma_runtime_wire::wire::{v4::MutationRefusal, FencedReceipt};
use http::StatusCode;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use super::guarded_mutation_policy::{
    guarded_mutation_fence_allowed, guarded_mutation_status, GuardedFence, GuardedStatus,
};

pub struct GuardedMutationTrace<'a> {
    pub operation: &'static str,
    pub rt_op_id: &'a str,
    pub request_fence: u64,
    pub sandbox_id: Option<&'a str>,
    pub runtime_pod_uid: Option<&'a str>,
}

type MutationReply<T, E> = Result<Result<FencedReceipt<T>, MutationRefusal>, E>;

/// Decode after transport admission and validate the receipt before recording
/// a decision. The caller validates the route-specific identities in the body.
// formal: blocked — Decode and record the guarded reply with the original typed validation. | Serde, route validation and tracing | Apply guarded_mutation_status and guarded_mutation_fence_allowed to the actual response. | guarded_close_telemetry::tests::uncorrelated_and_unavailable_replies_do_not_record_a_guarded_decision
pub fn decode_guarded_mutation<T: DeserializeOwned, E>(
    trace: GuardedMutationTrace<'_>,
    status: StatusCode,
    bytes: &[u8],
    validate: impl FnOnce(&T) -> Result<(), E>,
    invalid: impl Fn() -> E,
    unavailable: impl FnOnce(StatusCode) -> E,
) -> MutationReply<T, E> {
    match guarded_mutation_status(status.as_u16()) {
        GuardedStatus::CheckStaleFence => {
            let refusal = serde_json::from_slice(bytes).map_err(|_| invalid())?;
            let MutationRefusal::StaleFence { current_fence } = refusal;
            if !guarded_mutation_fence_allowed(
                trace.request_fence,
                GuardedFence::Stale(current_fence),
            ) {
                return Err(invalid());
            }
            record(&trace, "stale_fence", current_fence);
            Ok(Err(refusal))
        }
        GuardedStatus::Unavailable => Err(unavailable(status)),
        GuardedStatus::CheckReceipt => {
            let receipt: FencedReceipt<T> = serde_json::from_slice(bytes).map_err(|_| invalid())?;
            if !guarded_mutation_fence_allowed(
                trace.request_fence,
                GuardedFence::Acknowledged(receipt.authority_fence),
            ) {
                return Err(invalid());
            }
            validate(&receipt.receipt)?;
            record(&trace, "acknowledged", receipt.authority_fence);
            Ok(Ok(receipt))
        }
        GuardedStatus::Reject => Err(invalid()),
    }
}

// formal: blocked — Publish the exact safe trace fields after the caller's checked disposition. | tracing and SHA-256 | Preserve the original telemetry field set and redaction. | guarded_close_telemetry::tests::matching_guarded_receipt_records_its_fence
fn record(trace: &GuardedMutationTrace<'_>, outcome: &'static str, response_fence: u64) {
    tracing::info!(
        parent: None,
        operation = trace.operation,
        outcome,
        request_fence = trace.request_fence,
        response_fence,
        rt_op_id_sha256 = %sha256(trace.rt_op_id),
        sandbox_id_sha256 = ?trace.sandbox_id.map(sha256),
        runtime_pod_uid = trace.runtime_pod_uid,
        "guarded runtime response"
    );
}

// formal: blocked — Render the original telemetry digest. | sha2::Sha256 and formatting | Keep the raw identifier out of the trace. | guarded_close_telemetry::tests::matching_guarded_receipt_records_its_fence
fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

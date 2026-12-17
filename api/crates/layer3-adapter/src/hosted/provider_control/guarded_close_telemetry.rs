use http::StatusCode;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use super::RuntimeEndpoint;
use crate::wire::{v4::MutationRefusal, FencedReceipt};
use crate::AdapterError;

type MutationReply<T> = crate::Result<Result<FencedReceipt<T>, MutationRefusal>>;

/// Decode after transport admission and validate the receipt before recording
/// a decision. The caller validates the route-specific identities in the body.
pub(in crate::hosted) fn decode_guarded_mutation<T: DeserializeOwned>(
    endpoint: &RuntimeEndpoint,
    operation: &'static str,
    rt_op_id: &str,
    request_fence: u64,
    status: StatusCode,
    bytes: &[u8],
    validate: impl FnOnce(&T) -> crate::Result<()>,
) -> MutationReply<T> {
    let invalid = || AdapterError::Rejected("invalid guarded runtime response".into());
    if status == StatusCode::CONFLICT {
        let refusal = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        let MutationRefusal::StaleFence { current_fence } = refusal;
        if current_fence <= request_fence {
            return Err(invalid());
        }
        record(
            endpoint,
            operation,
            rt_op_id,
            request_fence,
            "stale_fence",
            current_fence,
        );
        return Ok(Err(refusal));
    }
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return Err(AdapterError::Unavailable(format!(
            "guarded runtime request returned {status}"
        )));
    }
    if !status.is_success() {
        return Err(invalid());
    }
    let receipt: FencedReceipt<T> = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if receipt.authority_fence != request_fence {
        return Err(invalid());
    }
    validate(&receipt.receipt)?;
    record(
        endpoint,
        operation,
        rt_op_id,
        request_fence,
        "acknowledged",
        receipt.authority_fence,
    );
    Ok(Ok(receipt))
}

fn record(
    endpoint: &RuntimeEndpoint,
    operation: &'static str,
    rt_op_id: &str,
    request_fence: u64,
    outcome: &'static str,
    response_fence: u64,
) {
    tracing::info!(
        parent: None,
        operation,
        outcome,
        request_fence,
        response_fence,
        rt_op_id_sha256 = %sha256(rt_op_id),
        sandbox_id_sha256 = ?endpoint.native_identity()
            .and_then(|identity| identity.sandbox_id.as_deref()).map(sha256),
        runtime_pod_uid = endpoint.native_binding().map(|(_, pod)| pod.pod_uid.as_str()),
        "guarded runtime response"
    );
}

fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

#[cfg(test)]
#[path = "guarded_close_telemetry_tests.rs"]
mod tests;

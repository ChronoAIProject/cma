use sha2::{Digest as _, Sha256};

use super::{RequestFrame, ResponseFrame, RuntimeEndpoint};

pub(super) fn record(endpoint: &RuntimeEndpoint, request: &RequestFrame, response: &ResponseFrame) {
    let (RequestFrame::CloseConfirmedAgentOpen(request), Some((_, pod))) =
        (request, endpoint.native_binding())
    else {
        return;
    };

    const OPERATION: &str = "close_confirmed_agent_open";
    let (response_tag, receipt_fence, code, retryable) = match response {
        ResponseFrame::CloseConfirmedAgentOpen(receipt) => {
            (OPERATION, Some(receipt.authority_fence), None, None)
        }
        ResponseFrame::Failure(failure) => (
            "failure",
            None,
            Some(match failure.code.as_str() {
                "agent_process_close_unproved" => "agent_process_close_unproved",
                "agent_process_close_runtime_changed" => "agent_process_close_runtime_changed",
                _ => "other",
            }),
            Some(failure.retryable),
        ),
        _ => return,
    };

    let close = &request.request.close;
    let runtime = &request.request.runtime;
    // Correlation has checked that the receipt echoes the Close operation ID,
    // digest, Agent slot and fence. The shared fields identify both frames.
    tracing::info!(
        parent: None,
        operation = OPERATION,
        response_tag,
        request_fence = request.authority_fence,
        receipt_fence,
        code,
        retryable,
        close_operation_id_sha256 = %sha256(&close.operation_id),
        close_request_sha256 = crate::hosted::reply::valid_sha256(&close.request_sha256)
            .then_some(close.request_sha256.as_str()),
        sandbox_id_sha256 = %sha256(&runtime.runtime.sandbox_id),
        agent_id_sha256 = %sha256(close.agent_id.as_str()),
        runtime_pod_uid = %pod.pod_uid,
        runtime_boot_id_sha256 = %sha256(&runtime.boot_id),
        runtime_generation = runtime.runtime.generation,
        "guarded Agent Close response"
    );
}

fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

#[cfg(test)]
#[path = "guarded_close_telemetry_tests.rs"]
mod tests;

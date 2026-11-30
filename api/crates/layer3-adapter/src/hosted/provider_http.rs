use futures_util::StreamExt as _;

use crate::wire::{ResponseFrame, WireFailure};
use crate::AdapterError;

pub(super) const CONTROL_RESPONSE_BYTES: usize = 384 * 1024 * 1024;
pub(super) const MUTATION_REFUSAL_BYTES: usize = 4096;

pub(super) async fn decode_control(
    response: reqwest::Response,
    _operation: crate::wire::WireOperation,
) -> crate::Result<ResponseFrame> {
    let status = response.status();
    let bytes = bounded_body(response, CONTROL_RESPONSE_BYTES).await?;
    decode_control_bytes(status, &bytes)
}

pub(super) async fn bounded_body(
    response: reqwest::Response,
    limit: usize,
) -> crate::Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(AdapterError::Rejected(
            "runtime control response exceeds the size limit".into(),
        ));
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            AdapterError::Unavailable("runtime control body was interrupted".into())
        })?;
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(AdapterError::Rejected(
                "runtime control response exceeds the size limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) fn decode_control_bytes(
    status: http::StatusCode,
    bytes: &[u8],
) -> crate::Result<ResponseFrame> {
    if !status.is_success() {
        let detail = String::from_utf8_lossy(bytes);
        let message = format!("runtime control returned {status}: {detail}");
        return if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            Err(AdapterError::Unavailable(message))
        } else {
            Err(AdapterError::Rejected(message))
        };
    }
    serde_json::from_slice(bytes)
        .map_err(|_| AdapterError::Rejected("runtime control response is malformed".into()))
}

pub(super) fn mutation_identity_conflict(bytes: &[u8]) -> Option<AdapterError> {
    #[derive(serde::Deserialize)]
    struct Failure<'a> {
        t: &'a str,
        code: &'a str,
        retryable: bool,
    }
    let failure: Failure<'_> = serde_json::from_slice(bytes).ok()?;
    (failure.t == "failure"
        && !failure.retryable
        && matches!(
            failure.code,
            "runtime_mutation_replay_mismatch" | "mutation_authority_conflict"
        ))
    .then(|| AdapterError::OperationIdentityConflict(failure.code.to_owned()))
}

pub(super) fn runtime_failure(failure: WireFailure) -> AdapterError {
    super::reply::failure_error(failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_nonretryable_identity_codes_enable_reconnect_compatibility() {
        for (code, retryable, conflict) in [
            ("mutation_authority_conflict", false, true),
            ("runtime_mutation_replay_mismatch", false, true),
            ("mutation_authority_conflict", true, false),
            ("mutation_authority_stale", false, false),
            ("mutation_authority_retired", false, false),
            ("runtime_mutation_replay_mismatch_suffix", false, false),
            ("agent_process_not_live", false, false),
        ] {
            let bytes = serde_json::to_vec(&serde_json::json!({
                "t": "failure",
                "code": code,
                "detail": "runtime_mutation_replay_mismatch",
                "retryable": retryable,
            }))
            .unwrap();
            let error = mutation_identity_conflict(&bytes);
            assert_eq!(
                matches!(error, Some(AdapterError::OperationIdentityConflict(_))),
                conflict
            );
        }
    }
}

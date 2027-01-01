//! Bounded provider control response and guarded mutation refusal decoding.
use super::provider_http_policy::{
    control_body_chunk_allowed, control_body_length_allowed, control_http_status,
    mutation_failure_status_allowed, mutation_http_failure, workspace_discard_matches,
    ControlStatus, MutationFailureRoute,
};
use cma_runtime_wire::{
    runtime_failure::WireValueError,
    wire::{
        v4::{
            InitializeWorkspaceFailureEvidence, InitializeWorkspaceFailureResponse,
            InitializeWorkspaceRequest,
        },
        ResponseFrame,
    },
};
use futures_util::StreamExt as _;

pub const CONTROL_RESPONSE_BYTES: usize = 384 * 1024 * 1024;
pub const MUTATION_REFUSAL_BYTES: usize = 4096;

// formal: blocked — Read the bounded original body and decode its exact status. | reqwest streaming and JSON decoder | Apply the original response size and status rules. | provider_control_http::control_response_preserves_status_and_boundaries
pub async fn decode_control(response: reqwest::Response) -> Result<ResponseFrame, WireValueError> {
    let status = response.status();
    let bytes = bounded_body(response, CONTROL_RESPONSE_BYTES).await?;
    decode_control_bytes(status, &bytes)
}

// formal: blocked — Reject declared or received bytes beyond the original limit. | reqwest streaming | Pass each actual length to the checked body rules and never append an excess chunk. | provider_control_http::control_response_preserves_status_and_boundaries
pub async fn bounded_body(
    response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, WireValueError> {
    if !control_body_length_allowed(response.content_length(), limit) {
        return Err(WireValueError::Rejected(
            "runtime control response exceeds the size limit".into(),
        ));
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            WireValueError::Unavailable("runtime control body was interrupted".into())
        })?;
        if !control_body_chunk_allowed(bytes.len(), chunk.len(), limit) {
            return Err(WireValueError::Rejected(
                "runtime control response exceeds the size limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

// formal: blocked — Classify the original HTTP status before decoding the control frame. | HTTP status and Serde JSON | Apply control_http_status and preserve the original refusal detail and response. | provider_control_http::control_response_preserves_status_and_boundaries
pub fn decode_control_bytes(
    status: http::StatusCode,
    bytes: &[u8],
) -> Result<ResponseFrame, WireValueError> {
    match control_http_status(status.as_u16()) {
        ControlStatus::Success => serde_json::from_slice(bytes)
            .map_err(|_| WireValueError::Rejected("runtime control response is malformed".into())),
        ControlStatus::Unavailable => Err(WireValueError::Unavailable(format!(
            "runtime control returned {status}: {}",
            String::from_utf8_lossy(bytes)
        ))),
        ControlStatus::Rejected => Err(WireValueError::Rejected(format!(
            "runtime control returned {status}: {}",
            String::from_utf8_lossy(bytes)
        ))),
    }
}

pub struct DecodedMutationFailure<'a> {
    pub route: MutationFailureRoute,
    pub code: &'a str,
    pub detail: &'a str,
}

// formal: blocked — Decode the actual guarded failure, preserving its complete classification. | Serde JSON | Apply mutation_http_failure to the original status, tag, code, detail and retryability. | provider_control_http::mutation_failure_uses_the_original_status_tag_and_retry_flag
pub fn decode_mutation_failure<'a>(
    status: http::StatusCode,
    bytes: &'a [u8],
    install_skill: bool,
    checkout: Option<&str>,
) -> Option<DecodedMutationFailure<'a>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Failure<'a> {
        t: &'a str,
        code: &'a str,
        detail: &'a str,
        retryable: bool,
    }
    if !mutation_failure_status_allowed(status.as_u16()) {
        return None;
    }
    let failure: Failure<'_> = serde_json::from_slice(bytes).ok()?;
    let route = mutation_http_failure(
        status.as_u16(),
        failure.t,
        failure.code,
        failure.detail,
        failure.retryable,
        install_skill,
        checkout,
    );
    Some(DecodedMutationFailure {
        route,
        code: failure.code,
        detail: failure.detail,
    })
}

// formal: blocked — Bind the Workspace discard to every original request identity. | Serde JSON | Apply workspace_discard_matches to the actual decoded fields before returning the unchanged evidence. | provider_control_http::workspace_discard_matches_every_original_field
pub fn decode_workspace_discard(
    request: &InitializeWorkspaceRequest,
    bytes: &[u8],
) -> Option<InitializeWorkspaceFailureEvidence> {
    let InitializeWorkspaceFailureResponse::Discarded(evidence) =
        serde_json::from_slice(bytes).ok()?;
    if workspace_discard_matches(
        (
            &request.request.rt_op_id,
            &request.request.workspace.workspace_id,
            &request.request.workspace.name,
            request.authority_fence,
        ),
        (
            &evidence.rt_op_id,
            &evidence.workspace_id,
            &evidence.name,
            evidence.authority_fence,
        ),
    ) {
        Some(evidence)
    } else {
        None
    }
}

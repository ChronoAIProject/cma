use axum::{
    extract::{rejection::JsonRejection, Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    sandbox::agent_io::{
        CommandSubmissionSource, QueuedCancellationTarget, QueuedInterruptSubmission,
    },
};
use serde::Deserialize;
use utoipa::ToSchema;

use super::{controls, error, interruption, interruption::V2Interruption, ResponsesV2State};
use crate::AuthenticatedResourceCaller;

#[cfg(test)]
mod tests;

// Existing clients reject unknown fields, including booleans set to false.
// formal: core — Read the original send-now preference tokens without accepting quoted values. | replay_rules::send_now_preference
pub(super) fn requested(headers: &HeaderMap) -> bool {
    headers.get_all("prefer").iter().any(|field| {
        field.to_str().is_ok_and(|value| {
            crate::replay_rules::send_now_preference(value.as_bytes())
                && cma_api_rest::prefer_field_matches(value.as_bytes(), b"cma-send-now")
        })
    })
}

// formal: no decision — Attach the fixed Prefer variance header.
pub(super) fn observation(value: impl serde::Serialize) -> Response {
    let mut response = Json(value).into_response();
    response
        .headers_mut()
        .append(header::VARY, HeaderValue::from_static("Prefer"));
    response
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct V2SendNowRequest {
    /// Message command from the selected queued input.
    pub source_command_id: String,
    /// Revision of the saved input whose text should be sent.
    #[schema(minimum = 1, maximum = 9223372036854775807_u64)]
    pub expected_command_revision: u64,
    /// Response currently running on the same Agent.
    pub active_response_id: String,
    #[schema(minimum = 1, maximum = 9223372036854775807_u64)]
    pub turn_sequence: u64,
    #[schema(minimum = 1, maximum = 9223372036854775807_u64)]
    pub expected_agent_revision: u64,
}

// formal: no decision — Return the fixed send-now request refusal.
fn invalid() -> Response {
    error::field(
        "body",
        "invalid_send_now_request",
        "Supply only the queued command ID and revision, active response ID, turn sequence and Agent revision.",
    )
}

/// Stop the active turn and run the selected saved input next, ahead of the queue.
/// Request both observations with Prefer: cma-send-now. Require runtime_support.send_now
/// on the active response and send_now_eligible on the selected queued input.
/// After an uncertain reply retry with the original key and body, never a new input.
#[utoipa::path(post, path = "/api/v2/agents/{agent_id}/responses/{response_id}/send-now",
    tag = "response controls v2",
    request_body = V2SendNowRequest,
    params(("agent_id" = String, Path), ("response_id" = String, Path, description = "Queued response ID"),
        ("Idempotency-Key" = String, Header)),
    responses(
        (status = 202, description = "Interruption admitted. The selected input starts once the active turn ends.", body = V2Interruption),
        (status = 400, description = "invalid_json", body = error::ResponsesV2ErrorEnvelope),
        (status = 401, body = error::ResponsesV2ErrorEnvelope),
        (status = 403, body = error::ResponsesV2ErrorEnvelope),
        (status = 404, body = error::ResponsesV2ErrorEnvelope),
        (status = 409, description = "The queued input, active turn, revision or retained command identity changed.", body = error::ResponsesV2ErrorEnvelope),
        (status = 422, description = "Invalid request, unsupported capability or invalid idempotency key.", body = error::ResponsesV2ErrorEnvelope),
        (status = 429, body = error::ResponsesV2ErrorEnvelope),
        (status = 503, body = error::ResponsesV2ErrorEnvelope)
    ))]
// formal: core — Validate distinct active and queued response identifiers before admission. | replay_rules::queued_distinct
pub(super) async fn submit(
    State(state): State<ResponsesV2State>,
    auth: Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>,
    Path((agent_id, response_id)): Path<(String, String)>,
    headers: HeaderMap,
    query: controls::QueryResult,
    body: Result<Json<V2SendNowRequest>, JsonRejection>,
) -> Response {
    match crate::replay_rules::control_read(
        auth.as_ref().ok(),
        auth.as_ref()
            .ok()
            .and_then(|value| value.credential.as_ref()),
        true,
        query.as_ref().ok(),
    ) {
        crate::replay_rules::ControlRead::Unauthenticated => return error::unauthenticated(),
        crate::replay_rules::ControlRead::Query => return controls::query_error(),
        crate::replay_rules::ControlRead::Permit => {}
    }
    let Ok(auth) = auth else {
        return error::unauthenticated();
    };
    let Some(credential) = auth.credential.as_ref() else {
        return error::unauthenticated();
    };
    let body = match super::controls::decode_control(body) {
        Ok(body) => body,
        Err(422) => return invalid(),
        Err(_) => {
            return error::error(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "A JSON send now request is required.",
                Some("body"),
            )
        }
    };
    let control = match interruption::parse_target(
        agent_id,
        body.active_response_id,
        &headers,
        body.turn_sequence,
        body.expected_agent_revision,
    ) {
        Ok(control) => control,
        Err(problem) => return *problem,
    };
    let source = QueuedCancellationTarget {
        response_id: AgentResponseId(response_id),
        source_command_id: AgentCommandId(body.source_command_id),
        expected_command_revision: body.expected_command_revision,
    };
    if source.fingerprint(&control.agent_id).is_err()
        || !crate::replay_rules::queued_distinct(
            source.response_id.as_str(),
            control.target.response_id.as_str(),
        )
    {
        return invalid();
    }
    let result = state
        .commands
        .interrupt_with_queued_message(
            &auth.context,
            credential.value(),
            CommandSubmissionSource::Api,
            QueuedInterruptSubmission {
                agent_id: control.agent_id,
                source,
                target: control.target,
                expected_agent_revision: control.expected_agent_revision,
                idempotency_key: control.idempotency_key,
            },
        )
        .await;
    interruption::respond(result)
}

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::sandbox::agent_io::{
    CommandSubmissionSource, InterruptingMessageStatusView, InterruptingMessageSubmission,
    TargetedControlError, TargetedControlSubmission,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{controls, error, ResponsesV2State};
use crate::AuthenticatedResourceCaller;
use controls::shapes::{
    V2CommandStatus, V2ResponseControlCommand, V2ResponseControlRequest, V2ResponseControlTarget,
};

#[cfg(test)]
mod tests;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct V2InterruptRequest {
    pub turn_sequence: u64,
    pub expected_agent_revision: u64,
    pub text: String,
}

#[derive(Serialize, ToSchema)]
pub struct V2Interruption {
    pub object: &'static str,
    pub control: V2CommandStatus,
    /// A distinct response admitted atomically with the cancellation. It starts
    /// only after the active turn ends, ahead of existing ordinary queued input.
    pub response: V2CommandStatus,
    pub target: V2ResponseControlTarget,
    pub expected_agent_revision: u64,
}

impl From<InterruptingMessageStatusView> for V2Interruption {
    // formal: no decision — Carry both committed statuses and the original target into the wire projection.
    fn from(value: InterruptingMessageStatusView) -> Self {
        Self {
            object: "cma.response.interruption",
            control: value.control.into(),
            response: value.response.into(),
            target: value.target.into(),
            expected_agent_revision: value.expected_agent_revision,
        }
    }
}

type Auth = Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>;

// formal: core — Supply the original coordinates to the shared cancellation parser. | replay_rules::control_coordinates
pub(super) fn parse_target(
    agent_id: String,
    response_id: String,
    headers: &HeaderMap,
    turn_sequence: u64,
    expected_agent_revision: u64,
) -> Result<TargetedControlSubmission, Box<Response>> {
    controls::parse::parse(
        agent_id,
        response_id,
        headers,
        V2ResponseControlRequest {
            turn_sequence,
            expected_agent_revision,
            command: V2ResponseControlCommand::Cancel {},
        },
    )
}

/// Retain the exact key and body after an uncertain reply. The cancellation and
/// new input are one atomic admission, and retrying never creates another turn.
#[utoipa::path(post, path = "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt", tag = "response controls v2",
    request_body = V2InterruptRequest,
    params(("agent_id" = String, Path), ("response_id" = String, Path), ("Idempotency-Key" = String, Header)),
    responses((status = 202, body = V2Interruption), (status = 400, body = serde_json::Value),
        (status = 401, body = serde_json::Value), (status = 403, body = serde_json::Value),
        (status = 404, body = serde_json::Value), (status = 409, body = serde_json::Value),
        (status = 422, body = serde_json::Value), (status = 429, body = serde_json::Value),
        (status = 503, body = serde_json::Value)))]
// formal: core — Validate the current caller and interruption text before applying the original target and key. | replay_rules::interruption_text
pub(super) async fn submit(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    Path((agent_id, response_id)): Path<(String, String)>,
    headers: HeaderMap,
    query: controls::QueryResult,
    body: Result<Json<V2InterruptRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    use crate::replay_rules::{control_read, interruption_text, ControlRead};
    match control_read(
        auth.as_ref().ok(),
        auth.as_ref()
            .ok()
            .and_then(|value| value.credential.as_ref()),
        true,
        query.as_ref().ok(),
    ) {
        ControlRead::Unauthenticated => return error::unauthenticated(),
        ControlRead::Query => return controls::query_error(),
        ControlRead::Permit => {}
    }
    let auth = auth.expect("authenticated interruption caller");
    let credential = auth
        .credential
        .as_ref()
        .expect("delegated interruption credential");
    let body = match controls::decode_control(body) {
        Ok(body) => body,
        Err(422) => {
            return error::field(
                "body",
                "invalid_interrupt_request",
                "Supply only turn_sequence, expected_agent_revision and nonempty text.",
            )
        }
        Err(_) => {
            return error::error(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "A JSON interruption request is required.",
                Some("body"),
            )
        }
    };
    if !interruption_text(&body.text, layer2_core::sandbox::MAX_AGENT_MESSAGE_BYTES) {
        return error::field(
            "text",
            "invalid_interrupt_request",
            "Supply bounded nonempty text.",
        );
    }
    let control = match parse_target(
        agent_id,
        response_id,
        &headers,
        body.turn_sequence,
        body.expected_agent_revision,
    ) {
        Ok(control) => control,
        Err(response) => return *response,
    };
    let result = state
        .commands
        .interrupt_with_message(
            &auth.context,
            credential.value(),
            CommandSubmissionSource::Api,
            InterruptingMessageSubmission {
                agent_id: control.agent_id,
                target: control.target,
                expected_agent_revision: control.expected_agent_revision,
                text: body.text,
                idempotency_key: control.idempotency_key,
            },
        )
        .await;
    respond(result)
}

// formal: core — Map the original interruption outcome and its distinct admitted response. | replay_rules::interruption_result
pub(super) fn respond(
    result: Result<InterruptingMessageStatusView, TargetedControlError>,
) -> Response {
    use crate::replay_rules::{interruption_result, InterruptionFailure, InterruptionResult};
    let observed = match &result {
        Ok(value) => Ok(value),
        Err(TargetedControlError::NotAdmitted) => Err(InterruptionFailure::NotAdmitted),
        Err(TargetedControlError::CapabilityUnsupported) => {
            Err(InterruptionFailure::CapabilityUnsupported)
        }
        Err(TargetedControlError::Admission(_)) => Err(InterruptionFailure::Admission),
    };
    match interruption_result(observed) {
        InterruptionResult::Accepted => {
            let Ok(value) = result else { unreachable!("admitted interruption") };
            (StatusCode::ACCEPTED, Json(V2Interruption::from(value))).into_response()
        }
        InterruptionResult::Stale => error::error(
            StatusCode::CONFLICT, "response_interrupt_not_admitted",
            "The original interruption was not admitted and its Agent revision is permanently stale. Observe again before creating a new intent.", None,
        ),
        InterruptionResult::Unsupported => error::error(
            StatusCode::UNPROCESSABLE_ENTITY, "capability_unsupported",
            "The observed Agent runtime does not support interruption.", None,
        ),
        InterruptionResult::Refused => {
            let Err(TargetedControlError::Admission(value)) = result else { unreachable!("refused interruption") };
            controls::error::admission(value)
        }
    }
}

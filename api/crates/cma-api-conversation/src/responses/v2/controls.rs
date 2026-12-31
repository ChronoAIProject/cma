use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    sandbox::agent_io::CommandSubmissionSource,
    AgentId,
};
use serde::Deserialize;

use super::{error as response_error, ResponsesV2State};
use crate::AuthenticatedResourceCaller;

pub(super) mod error;
#[cfg(test)]
pub(crate) mod fixtures;
#[cfg(test)]
mod inspection_tests;
pub(super) mod parse;
pub(super) mod shapes;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod validation_tests;

use shapes::{V2CommandStatus, V2ResponseControl, V2ResponseControlRequest, V2ResponseControls};
type Auth = Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NoQuery {}
pub(super) type QueryResult = Result<Query<NoQuery>, axum::extract::rejection::QueryRejection>;

// formal: no decision — Render the fixed query refusal.
pub(super) fn query_error() -> Response {
    response_error::field(
        "query",
        "controls_field_unsupported",
        "This control endpoint accepts no query parameters.",
    )
}

// formal: core — Map the original JSON extraction outcome before applying the route-specific error text. | replay_rules::control_body
pub(super) fn decode_control<T>(
    body: Result<Json<T>, axum::extract::rejection::JsonRejection>,
) -> Result<T, u16> {
    use crate::replay_rules::{control_body, ControlBodyKind};
    let kind = match &body {
        Ok(_) => ControlBodyKind::Decoded,
        Err(axum::extract::rejection::JsonRejection::JsonDataError(_)) => ControlBodyKind::Data,
        Err(_) => ControlBodyKind::Json,
    };
    match control_body(kind) {
        None => Ok(body.expect("decoded control body").0),
        Some(status) => Err(status),
    }
}

// formal: core — Preserve the Axum data and JSON refusal classes. | replay_rules::control_body
pub(super) fn decode_body(
    body: Result<Json<V2ResponseControlRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<V2ResponseControlRequest, Box<Response>> {
    match decode_control(body) {
        Ok(body) => Ok(body),
        Err(422) => Err(Box::new(response_error::field(
            "body",
            "invalid_control_request",
            "Supply only turn_sequence, expected_agent_revision and a supported control command.",
        ))),
        Err(_) => Err(Box::new(response_error::error(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "A JSON response control request is required.",
            Some("body"),
        ))),
    }
}

#[utoipa::path(get, path = "/api/v2/agents/{agent_id}/responses/{response_id}/controls", tag = "response controls v2",
    params(("agent_id" = String, Path), ("response_id" = String, Path),
        ("Prefer" = Option<String>, Header, description = "Use cma-send-now to request support for sending queued input now.")),
    responses((status = 200, body = V2ResponseControls), (status = 401, body = serde_json::Value), (status = 403, body = serde_json::Value),
        (status = 404, body = serde_json::Value), (status = 422, body = serde_json::Value), (status = 503, body = serde_json::Value)))]
// formal: core — Read control eligibility for the selected Agent and response. | replay_rules::control_read
pub(super) async fn observe(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    opening: super::routes::Opening,
    Path((agent_id, response_id)): Path<(String, String)>,
    headers: HeaderMap,
    query: QueryResult,
) -> Response {
    match crate::replay_rules::control_read(
        auth.as_ref().ok(),
        auth.as_ref()
            .ok()
            .and_then(|value| value.credential.as_ref()),
        false,
        query.as_ref().ok(),
    ) {
        crate::replay_rules::ControlRead::Unauthenticated => {
            return response_error::unauthenticated()
        }
        crate::replay_rules::ControlRead::Query => return query_error(),
        crate::replay_rules::ControlRead::Permit => {}
    }
    let Ok(auth) = auth else {
        return response_error::unauthenticated();
    };
    match state
        .commands
        .observe_response_controls_with_opening(
            &auth.context,
            auth.credential
                .as_ref()
                .map(|credential| credential.value()),
            &AgentId(agent_id),
            &AgentResponseId(response_id),
            opening.as_deref(),
        )
        .await
    {
        Ok(mut value) => {
            value.send_now &= super::send_now::requested(&headers);
            super::send_now::observation(V2ResponseControls::from(value))
        }
        Err(value) => error::admission(value),
    }
}

/// Preserve the exact key and body after a lost reply. A 202 accepts the command;
/// its later delivery does not prove that the response has been cancelled.
#[utoipa::path(post, path = "/api/v2/agents/{agent_id}/responses/{response_id}/controls", tag = "response controls v2",
    request_body = V2ResponseControlRequest,
    params(("agent_id" = String, Path), ("response_id" = String, Path), ("Idempotency-Key" = String, Header)),
    responses((status = 202, body = V2ResponseControl), (status = 400, body = serde_json::Value), (status = 401, body = serde_json::Value),
        (status = 403, description = "For resolve_approval, approval_requires_external_caller. Ask the owner to sign in or an authorized agent outside this Sandbox to answer.", body = serde_json::Value), (status = 404, body = serde_json::Value), (status = 409, body = serde_json::Value),
        (status = 422, body = serde_json::Value), (status = 429, body = serde_json::Value), (status = 503, body = serde_json::Value)))]
// formal: core — Check the selected caller and approval origin before control admission. | replay_rules::control_origin
pub(super) async fn submit(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    Path((agent_id, response_id)): Path<(String, String)>,
    headers: HeaderMap,
    query: QueryResult,
    body: Result<Json<V2ResponseControlRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    match crate::replay_rules::control_read(
        auth.as_ref().ok(),
        auth.as_ref()
            .ok()
            .and_then(|value| value.credential.as_ref()),
        true,
        query.as_ref().ok(),
    ) {
        crate::replay_rules::ControlRead::Unauthenticated => {
            return response_error::unauthenticated()
        }
        crate::replay_rules::ControlRead::Query => return query_error(),
        crate::replay_rules::ControlRead::Permit => {}
    }
    let Ok(auth) = auth else {
        return response_error::unauthenticated();
    };
    let Some(credential) = auth.credential.as_ref() else {
        return response_error::unauthenticated();
    };
    let body = match decode_body(body) {
        Ok(body) => body,
        Err(response) => return *response,
    };
    let submission = match parse::parse(agent_id, response_id, &headers, body) {
        Ok(value) => value,
        Err(value) => return *value,
    };
    use crate::replay_rules::{control_origin, ControlCommand};
    use layer2_core::sandbox::agent_io::AgentCommand;
    let command = match &submission.command {
        AgentCommand::AnswerApproval { .. } => ControlCommand::ResolveApproval,
        AgentCommand::Steer { .. } => ControlCommand::Steer,
        _ => ControlCommand::Cancel,
    };
    if control_origin(command) {
        if let Err(value) = state
            .reads
            .check_approval_origin(
                &auth.context.caller,
                Some(auth.approval_context()),
                &submission.agent_id,
            )
            .await
        {
            return error::admission(value);
        }
    }
    match state
        .commands
        .admit_response_control(
            &auth.context,
            credential.value(),
            CommandSubmissionSource::Api,
            submission,
        )
        .await
    {
        Ok(value) => (StatusCode::ACCEPTED, Json(V2ResponseControl::from(value))).into_response(),
        Err(value) => error::control(value),
    }
}

#[utoipa::path(get, path = "/api/v2/commands/{command_id}", tag = "response controls v2",
    params(("command_id" = String, Path)), responses((status = 200, body = V2CommandStatus),
        (status = 401, body = serde_json::Value), (status = 403, body = serde_json::Value), (status = 404, body = serde_json::Value),
        (status = 422, body = serde_json::Value), (status = 503, body = serde_json::Value)))]
// formal: core — Read the command status under the selected caller. | replay_rules::control_read
pub(super) async fn status(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    Path(command_id): Path<String>,
    query: QueryResult,
) -> Response {
    match crate::replay_rules::control_read(
        auth.as_ref().ok(),
        auth.as_ref()
            .ok()
            .and_then(|value| value.credential.as_ref()),
        false,
        query.as_ref().ok(),
    ) {
        crate::replay_rules::ControlRead::Unauthenticated => {
            return response_error::unauthenticated()
        }
        crate::replay_rules::ControlRead::Query => return query_error(),
        crate::replay_rules::ControlRead::Permit => {}
    }
    let Ok(auth) = auth else {
        return response_error::unauthenticated();
    };
    match state
        .commands
        .command_status(
            &auth.context,
            auth.credential
                .as_ref()
                .map(|credential| credential.value()),
            &AgentCommandId(command_id),
        )
        .await
    {
        Ok(value) => Json(V2CommandStatus::from(value)).into_response(),
        Err(value) => error::admission(value),
    }
}

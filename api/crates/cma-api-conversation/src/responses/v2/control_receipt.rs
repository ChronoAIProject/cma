use std::time::Duration;

use axum::{
    extract::{Extension, MatchedPath, Path, Request, State},
    http::HeaderMap,
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::sandbox::agent_io::{CommandAdmissionError, CommandAuthorizationError};
use serde::Serialize;
use tokio::time::Instant;
use utoipa::ToSchema;

use super::{controls, error, ResponsesV2State};
use crate::AuthenticatedResourceCaller;

#[cfg(test)]
mod tests;
use controls::shapes::{V2ResponseControl, V2ResponseControlCommand, V2ResponseControlRequest};

pub use crate::replay_rules::CONTROL_RECEIPT_PATH;
const INGRESS_BUDGET: Duration = Duration::from_secs(5);
const DATA_BUDGET: Duration = Duration::from_secs(2);

// formal: no decision — Forward the fixed unavailable response to the ingress adapter.
pub fn control_receipt_unavailable() -> Response {
    error::unavailable()
}

#[derive(Clone, Copy)]
pub(super) struct ReceiptDeadline(Instant);

/// Installed before resource authentication in the application router.
// formal: core — Use the matched route and method to preserve the original ingress deadline and privacy header. | replay_rules::receipt_path
pub async fn bound_control_receipt_request(mut request: Request, next: Next) -> Response {
    use crate::replay_rules::{receipt_completion, receipt_path, ReceiptPath};
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let mut response = match receipt_path(path, request.method().as_str()) {
        ReceiptPath::Other => return next.run(request).await,
        ReceiptPath::Private => next.run(request).await,
        ReceiptPath::Timed => {
            let deadline = Instant::now() + INGRESS_BUDGET;
            request.extensions_mut().insert(ReceiptDeadline(deadline));
            let reply = tokio::time::timeout_at(deadline, next.run(request))
                .await
                .ok();
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_nanos();
            if receipt_completion(remaining, reply.as_ref()) {
                reply.expect("completed lookup")
            } else {
                error::unavailable()
            }
        }
    };
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(super) enum V2ControlReceiptObservation {
    Admitted { control: Box<V2ResponseControl> },
    Unknown {},
}

/// Read the accepted cancellation corresponding to the original request.
#[utoipa::path(post, path = "/api/v2/agents/{agent_id}/responses/{response_id}/controls/lookup", tag = "response controls v2",
    request_body = V2ResponseControlRequest,
    params(("agent_id" = String, Path), ("response_id" = String, Path), ("Idempotency-Key" = String, Header)),
    responses((status = 200, body = V2ControlReceiptObservation), (status = 400, body = serde_json::Value),
        (status = 401, body = serde_json::Value), (status = 403, body = serde_json::Value),
        (status = 404, body = serde_json::Value), (status = 409, body = serde_json::Value),
        (status = 422, body = serde_json::Value), (status = 503, body = serde_json::Value)))]
// formal: no decision — Attach the private cache policy to every receipt outcome.
pub(super) async fn lookup(
    State(state): State<ResponsesV2State>,
    auth: Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>,
    Path((agent_id, response_id)): Path<(String, String)>,
    headers: HeaderMap,
    deadline: Option<Extension<ReceiptDeadline>>,
    query: controls::QueryResult,
    body: Result<Json<V2ResponseControlRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    crate::conversation::commands::no_store_receipt(
        lookup_receipt(
            state,
            auth,
            (agent_id, response_id),
            headers,
            deadline,
            query,
            body,
        )
        .await,
    )
    .await
}

// formal: core — Apply the cancellation-only gate, original read deadline and exact observed record. | replay_rules::receipt_observation
async fn lookup_receipt(
    state: ResponsesV2State,
    auth: Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>,
    (agent_id, response_id): (String, String),
    headers: HeaderMap,
    deadline: Option<Extension<ReceiptDeadline>>,
    query: controls::QueryResult,
    body: Result<Json<V2ResponseControlRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    use crate::replay_rules::{
        receipt_budget, receipt_command, receipt_observation, receipt_refusal, ControlCommand,
        ReceiptDeadlineChoice, ReceiptError, ReceiptObservation, ReceiptRefusal,
    };
    let source = auth
        .as_ref()
        .ok()
        .map(|value| value.context.credential_source.into());
    match receipt_refusal(
        state.control_receipt_lookup,
        false,
        source,
        auth.as_ref()
            .ok()
            .and_then(|value| value.credential.as_ref()),
        query.as_ref().ok(),
    ) {
        ReceiptRefusal::Missing => return error::missing(),
        ReceiptRefusal::Authentication => return error::unauthenticated(),
        ReceiptRefusal::Query => return controls::query_error(),
        ReceiptRefusal::Forbidden => unreachable!("control lookup has no input-only restriction"),
        ReceiptRefusal::Admit => {}
    }
    let auth = auth.expect("authenticated receipt caller");
    let credential = auth
        .credential
        .as_ref()
        .expect("delegated receipt credential");
    let body = match controls::decode_body(body) {
        Ok(body) => body,
        Err(response) => return *response,
    };
    let command = match &body.command {
        V2ResponseControlCommand::Cancel {} => ControlCommand::Cancel,
        V2ResponseControlCommand::Steer { .. } => ControlCommand::Steer,
        V2ResponseControlCommand::ResolveApproval { .. } => ControlCommand::ResolveApproval,
    };
    if !receipt_command(command) {
        return error::field(
            "command.type",
            "invalid_control_request",
            "Only cancellation receipts can be observed here.",
        );
    }
    let intent = match controls::parse::parse(agent_id, response_id, &headers, body) {
        Ok(intent) => intent,
        Err(response) => return *response,
    };
    let now = Instant::now();
    let ingress = deadline.map(|Extension(deadline)| deadline.0);
    let remaining = ingress.map(|at| at.saturating_duration_since(now).as_nanos());
    let end = match receipt_budget(remaining, DATA_BUDGET.as_nanos()) {
        ReceiptDeadlineChoice::Ingress => ingress.expect("original ingress deadline"),
        ReceiptDeadlineChoice::Data => now + DATA_BUDGET,
    };
    let result = state
        .commands
        .observe_control_receipt(&auth.context, credential.value(), intent, end)
        .await;
    let observed = match &result {
        Ok(value) => Ok(value.as_ref()),
        Err(CommandAdmissionError::Authority(CommandAuthorizationError::Revoked)) => {
            Err(ReceiptError::Revoked)
        }
        Err(_) => Err(ReceiptError::Other),
    };
    match receipt_observation(auth.context.credential_source.into(), observed) {
        ReceiptObservation::Admitted => {
            let Ok(Some(value)) = result else {
                unreachable!("admitted control")
            };
            Json(V2ControlReceiptObservation::Admitted {
                control: Box::new(value.into()),
            })
            .into_response()
        }
        ReceiptObservation::Unknown => {
            Json(V2ControlReceiptObservation::Unknown {}).into_response()
        }
        ReceiptObservation::Unauthenticated => {
            tracing::debug!("Stop receipt lookup refused an invalid independent credential");
            error::unauthenticated()
        }
        ReceiptObservation::Refusal => {
            let Err(value) = result else {
                unreachable!("refused control")
            };
            controls::error::admission(value)
        }
    }
}

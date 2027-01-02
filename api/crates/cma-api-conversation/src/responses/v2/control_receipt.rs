use std::time::Duration;

use axum::{
    extract::{Extension, MatchedPath, Path, Request, State},
    http::{HeaderMap, Method},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    resource_access::CredentialSource,
    sandbox::agent_io::{CommandAdmissionError, CommandAuthorizationError},
};
use serde::Serialize;
use tokio::time::Instant;
use utoipa::ToSchema;

use super::{controls, error, ResponsesV2State};
use crate::AuthenticatedResourceCaller;

#[cfg(test)]
mod tests;
use controls::shapes::{V2ResponseControl, V2ResponseControlCommand, V2ResponseControlRequest};

pub const CONTROL_RECEIPT_PATH: &str =
    "/api/v2/agents/{agent_id}/responses/{response_id}/controls/lookup";
const INGRESS_BUDGET: Duration = Duration::from_secs(5);
const DATA_BUDGET: Duration = Duration::from_secs(2);

pub fn control_receipt_unavailable() -> Response {
    error::unavailable()
}

#[derive(Clone, Copy)]
pub(super) struct ReceiptDeadline(Instant);

/// Installed before resource authentication in the application router.
pub async fn bound_control_receipt_request(mut request: Request, next: Next) -> Response {
    if request
        .extensions()
        .get::<MatchedPath>()
        .is_none_or(|path| path.as_str() != CONTROL_RECEIPT_PATH)
    {
        return next.run(request).await;
    }
    let mut response = if request.method() == Method::POST {
        let deadline = Instant::now() + INGRESS_BUDGET;
        request.extensions_mut().insert(ReceiptDeadline(deadline));
        match tokio::time::timeout_at(deadline, next.run(request)).await {
            Ok(response) if Instant::now() < deadline => response,
            _ => error::unavailable(),
        }
    } else {
        next.run(request).await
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

async fn lookup_receipt(
    state: ResponsesV2State,
    auth: Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>,
    (agent_id, response_id): (String, String),
    headers: HeaderMap,
    deadline: Option<Extension<ReceiptDeadline>>,
    query: controls::QueryResult,
    body: Result<Json<V2ResponseControlRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !state.control_receipt_lookup {
        return error::missing();
    }
    let Ok(auth) = auth else {
        return error::unauthenticated();
    };
    let Some(credential) = auth.credential.as_ref() else {
        return error::unauthenticated();
    };
    if query.is_err() {
        return controls::query_error();
    }
    let body = match controls::decode_body(body) {
        Ok(body) => body,
        Err(response) => return *response,
    };
    if !matches!(body.command, V2ResponseControlCommand::Cancel {}) {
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
    let data_end = Instant::now() + DATA_BUDGET;
    let end = deadline.map_or(data_end, |Extension(deadline)| deadline.0.min(data_end));
    match cma_conversation_service::TargetedControlReceiptReader::new(&state.commands)
        .observe_control_receipt(&auth.context, credential.value(), intent, end)
        .await
    {
        Ok(Some(value)) => Json(V2ControlReceiptObservation::Admitted {
            control: Box::new(value.into()),
        })
        .into_response(),
        Ok(None) => Json(V2ControlReceiptObservation::Unknown {}).into_response(),
        Err(CommandAdmissionError::Authority(CommandAuthorizationError::Revoked))
            if matches!(
                auth.context.credential_source,
                CredentialSource::Independent { .. }
            ) =>
        {
            tracing::debug!("Stop receipt lookup refused an invalid independent credential");
            error::unauthenticated()
        }
        Err(value) => controls::error::admission(value),
    }
}

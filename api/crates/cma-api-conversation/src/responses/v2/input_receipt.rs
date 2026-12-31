use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{sandbox::agent_io::CommandSubmissionSource, AgentId};
use serde_json::Value;

use super::{
    controls::shapes::V2CommandStatus, error, routes::CreateV2ResponseRequest, ResponsesV2State,
};
use crate::AuthenticatedResourceCaller;

/// A miss is indeterminate. The original command may have aged out of retention.
#[utoipa::path(post, path = "/api/v2/agents/{agent_id}/responses/receipt", tag = "responses v2",
    request_body = CreateV2ResponseRequest,
    params(("agent_id" = String, Path), ("Idempotency-Key" = String, Header)),
    responses((status = 200, body = Option<V2CommandStatus>), (status = 400, body = Value),
        (status = 401, body = Value), (status = 403, body = Value), (status = 404, body = Value),
        (status = 409, body = Value), (status = 422, body = Value), (status = 503, body = Value)))]
// formal: core — Require the delegated caller and original input before selecting its receipt reader. | replay_rules::input_receipt
pub(super) async fn lookup(
    State(state): State<ResponsesV2State>,
    auth: Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>,
    Path(agent_id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    use crate::replay_rules::{
        input_receipt, receipt_key, receipt_refusal, InputReceipt, ReceiptRefusal,
    };
    match receipt_refusal(
        true,
        true,
        auth.as_ref()
            .ok()
            .map(|value| value.context.credential_source.into()),
        auth.as_ref()
            .ok()
            .and_then(|value| value.credential.as_ref()),
        None::<&()>,
    ) {
        ReceiptRefusal::Authentication => return error::unauthenticated(),
        ReceiptRefusal::Forbidden => {
            return error::error(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This receipt is unavailable to this caller.",
                None,
            )
        }
        ReceiptRefusal::Missing | ReceiptRefusal::Query => unreachable!("input receipt route"),
        ReceiptRefusal::Admit => {}
    }
    let auth = auth.expect("authenticated input receipt caller");
    let credential = auth
        .credential
        .as_ref()
        .expect("delegated input credential");
    let mut keys = headers.get_all("idempotency-key").iter();
    let Some(key) = receipt_key(
        keys.next().and_then(|value| value.to_str().ok()),
        keys.next().map(|value| value.as_bytes()),
    ) else {
        return error::field(
            "Idempotency-Key",
            "invalid_idempotency_key",
            "Supply the original idempotency key.",
        );
    };
    let Ok(Json(body)) = body else {
        return error::error(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "Supply the original response request.",
            Some("body"),
        );
    };
    let read = input_receipt(body.get("event_context"), state.read_only_input_receipts);
    if matches!(read, InputReceipt::ExternalEvent) {
        return error::field(
            "event_context",
            "responses_field_unsupported",
            "Only Agent input receipts can be recovered here.",
        );
    }
    let submission = match super::parse::parse(body, Some(AgentId(agent_id)), key.to_owned()) {
        Ok(submission) => submission,
        Err(response) => return *response,
    };
    let result = if matches!(read, InputReceipt::ReadOnly) {
        state
            .commands
            .lookup_admitted_read_only(
                &auth.context,
                credential.value(),
                CommandSubmissionSource::Api,
                submission,
            )
            .await
    } else {
        state
            .commands
            .lookup_admitted(
                &auth.context,
                credential.value(),
                CommandSubmissionSource::Api,
                submission,
            )
            .await
    };
    match result {
        Ok(receipt) => Json(receipt.map(V2CommandStatus::from)).into_response(),
        Err(error) => error::admission(error),
    }
}

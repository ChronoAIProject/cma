use super::{error, read_cycle::ReadFailure, ResponsesV2State};
use axum::{http::StatusCode, response::Response};
use layer2_core::sandbox::{
    agent_io::{CommandOutputBinding, CommandReceiptView},
    AgentEventStreamAuthorization,
};

pub(super) const CODE: &str = "response_review_required";
pub(super) const MESSAGE: &str =
    "Needs review. Contact your CMA administrator about this response.";

// formal: no decision — Forward the review error to the public envelope.
pub(super) fn conflict() -> Response {
    error::error(StatusCode::CONFLICT, CODE, MESSAGE, None)
}

pub(super) async fn check(
    state: &ResponsesV2State,
    authorization: &AgentEventStreamAuthorization,
    receipt: &CommandReceiptView,
) -> Result<(), ReadFailure> {
    check_with_preflight(state, authorization, receipt, false)
        .await
        .map(|_| ())
}

pub(super) async fn check_with_preflight(
    state: &ResponsesV2State,
    authorization: &AgentEventStreamAuthorization,
    receipt: &CommandReceiptView,
    preflight: bool,
) -> Result<Option<CommandOutputBinding>, ReadFailure> {
    let (review_required, binding) = state
        .commands
        .response_read_disposition(authorization, receipt, preflight)
        .await
        .map_err(ReadFailure::Command)?;
    if review_required {
        Err(ReadFailure::ReviewRequired)
    } else {
        Ok(binding)
    }
}

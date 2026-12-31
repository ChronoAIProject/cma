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

// formal: no decision — Use the current review check and discard the successful binding.
pub(super) async fn check(
    state: &ResponsesV2State,
    authorization: &AgentEventStreamAuthorization,
    receipt: &CommandReceiptView,
) -> Result<(), ReadFailure> {
    check_with_preflight(state, authorization, receipt, false)
        .await
        .map(|_| ())
}

// formal: core — Require a cleared review before returning the observed binding. | replay_rules::read_review
pub(super) async fn check_with_preflight(
    state: &ResponsesV2State,
    authorization: &AgentEventStreamAuthorization,
    receipt: &CommandReceiptView,
    preflight: bool,
) -> Result<Option<CommandOutputBinding>, ReadFailure> {
    let observed = state
        .commands
        .response_read_disposition(authorization, receipt, preflight)
        .await
        .map_err(ReadFailure::Command)?;
    crate::replay_rules::read_review(observed).map_err(|_| ReadFailure::ReviewRequired)
}

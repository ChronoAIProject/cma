use super::{error, read_cycle::ReadFailure, ResponsesV2State};
use axum::{http::StatusCode, response::Response};
use layer2_core::sandbox::{agent_io::CommandReceiptView, AgentEventStreamAuthorization};

pub(super) const CODE: &str = "response_review_required";
pub(super) const MESSAGE: &str =
    "Needs review. Contact your CMA administrator about this response.";

pub(super) fn conflict() -> Response {
    error::error(StatusCode::CONFLICT, CODE, MESSAGE, None)
}

pub(super) async fn check(
    state: &ResponsesV2State,
    authorization: &AgentEventStreamAuthorization,
    receipt: &CommandReceiptView,
    verify_source: bool,
) -> Result<(), ReadFailure> {
    if state
        .commands
        .response_requires_review(authorization, receipt, verify_source)
        .await
        .map_err(ReadFailure::Command)?
    {
        Err(ReadFailure::ReviewRequired)
    } else {
        Ok(())
    }
}

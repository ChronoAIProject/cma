use super::{error, read_cycle::ReadFailure, ResponsesV2State};
use axum::{http::StatusCode, response::Response};
use layer2_core::sandbox::{
    agent_io::{CommandOutputBinding, CommandReceiptView},
    AgentEventStreamAuthorization,
};

mod to_cma_conversation_service;
pub(super) use to_cma_conversation_service::conflict;
pub(super) use to_cma_conversation_service::CODE;
pub(super) use to_cma_conversation_service::MESSAGE;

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

use crate::replay_rules::{queued_problem, QueueOperation, QueuedProblem};
use axum::{http::StatusCode, response::Response};
use layer2_core::sandbox::agent_io::{CommandAdmissionError, QueuedCancellationError};

use super::super::error;

// formal: core — Use the original queue operation and exact refusal. | replay_rules::queue_response
pub(super) fn cancellation(value: QueuedCancellationError) -> Response {
    error::queued_refusal(
        QueueOperation::Cancellation,
        value,
        || {
            error::error(StatusCode::CONFLICT,
            "queued_response_cancellation_not_admitted",
            "The original cancellation was not admitted and its source command revision is permanently stale. Observe again before creating a new intent.", None)
        },
        admission,
    )
}

// formal: core — Apply the queued refusal while retaining the original funding and authority failures. | replay_rules::queued_problem
pub(super) fn admission(value: CommandAdmissionError) -> Response {
    match queued_problem(error::command_fault(&value)) {
        QueuedProblem::Conflict => error::error(StatusCode::CONFLICT,
            "queued_response_cancellation_conflict",
            "The source command or current authority changed. Recover an uncertain cancellation with the original key and body.", None),
        QueuedProblem::Invalid => invalid(),
        QueuedProblem::Forward => error::admission(value),
    }
}

// formal: no decision — Render the fixed queued request refusal.
pub(super) fn invalid() -> Response {
    error::field(
        "body",
        "invalid_queued_cancellation_request",
        "Supply only the original source_command_id and positive expected_command_revision.",
    )
}

#[cfg(test)]
#[tokio::test]
async fn queued_cancellation_model_funding_contract() {
    crate::model_funding_problem_tests::assert_funding_contract(
        |value| cancellation(QueuedCancellationError::Admission(value.into())),
        true,
    )
    .await;
}

#[cfg(test)]
#[tokio::test]
async fn queued_cancellation_invalid_input_remains_invalid() {
    crate::model_funding_problem_tests::assert_invalid_contract(
        |value| cancellation(QueuedCancellationError::Admission(value.into())),
        "invalid_queued_cancellation_request",
    )
    .await;
}

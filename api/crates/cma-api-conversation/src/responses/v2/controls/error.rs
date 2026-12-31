use crate::replay_rules::{
    control_problem, targeted_reply, ControlFailure, ControlProblem, TargetedFailure, TargetedReply,
};
use axum::{http::StatusCode, response::Response};
use layer2_core::sandbox::agent_io::{
    CommandAdmissionError, CommandLedgerError, TargetedControlError,
};

use super::super::error;

// formal: core — Preserve permanent refusal, capability absence and original admission evidence. | replay_rules::targeted_reply
pub(super) fn control(value: TargetedControlError) -> Response {
    let failure = match value {
        TargetedControlError::CapabilityUnsupported => TargetedFailure::Capability,
        TargetedControlError::NotAdmitted => TargetedFailure::Stale,
        TargetedControlError::Admission(value) => TargetedFailure::Admission(value),
    };
    match targeted_reply(failure) {
        TargetedReply::Unsupported => error::field(
            "command.type",
            "capability_unsupported",
            "The observed Agent runtime does not support this control operation.",
        ),
        TargetedReply::NotAdmitted => error::error(
            StatusCode::CONFLICT,
            "response_control_not_admitted",
            "The original control was not admitted and its Agent revision is permanently stale. Observe again before creating a new intent.",
            None,
        ),
        TargetedReply::Admission(value) => admission(value),
    }
}

// formal: core — Keep external approval, busy controls and funding distinct from ordinary invalid input. | replay_rules::control_problem
pub(in crate::responses::v2) fn admission(value: CommandAdmissionError) -> Response {
    let failure = match &value {
        CommandAdmissionError::Ledger(CommandLedgerError::ApprovalRequiresExternalCaller) => {
            ControlFailure::ExternalApproval
        }
        CommandAdmissionError::Ledger(CommandLedgerError::ControlBusy) => ControlFailure::Busy,
        _ => ControlFailure::Command(error::command_fault(&value)),
    };
    match control_problem(failure) {
        ControlProblem::ExternalApproval => {
            let reason = CommandLedgerError::ApprovalRequiresExternalCaller;
            error::error(StatusCode::FORBIDDEN, reason.code(), &reason.to_string(), None)
        }
        ControlProblem::Busy => error::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "response_control_busy",
            "The response control is temporarily busy. Retry with the same idempotency key and body.",
            None,
        ),
        ControlProblem::Conflict => {
            error::error(StatusCode::CONFLICT, "response_control_conflict",
                "The observed Agent, response turn or pending approval cannot accept this control. Recover an uncertain admission with the original key and body; observe again before creating a new intent.", None)
        }
        ControlProblem::Invalid => {
            error::field("command", "invalid_control_request", "The response control request is invalid.")
        }
        ControlProblem::Forward => error::admission(value),
    }
}

#[cfg(test)]
#[tokio::test]
async fn control_model_funding_contract() {
    crate::model_funding_problem_tests::assert_funding_contract(
        |value| control(TargetedControlError::Admission(value.into())),
        true,
    )
    .await;
}

#[cfg(test)]
#[tokio::test]
async fn control_invalid_input_remains_invalid() {
    crate::model_funding_problem_tests::assert_invalid_contract(
        |value| control(TargetedControlError::Admission(value.into())),
        "invalid_control_request",
    )
    .await;
}

#[cfg(test)]
#[tokio::test]
async fn busy_control_allows_same_key_recovery() {
    let response = control(CommandLedgerError::ControlBusy.into());
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()["retry-after"], "1");
    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["error"]["code"], "response_control_busy");
}

use axum::{http::HeaderMap, response::Response};
use layer2_core::{
    ids::AgentResponseId,
    sandbox::agent_io::{AgentCommand, AgentInput, TargetedControlSubmission, TargetedResponse},
    AgentId,
};

use super::super::error;
use super::shapes::{V2ResponseControlCommand, V2ResponseControlRequest};

// formal: core — Check the original key, observation and identity before canonical command validation. | replay_rules::control_coordinates
pub(in crate::responses::v2) fn parse(
    agent_id: String,
    response_id: String,
    headers: &HeaderMap,
    request: V2ResponseControlRequest,
) -> Result<TargetedControlSubmission, Box<Response>> {
    let mut keys = headers.get_all("idempotency-key").iter();
    let first = keys.next();
    let second = keys.next();
    if !crate::replay_rules::control_header(
        first.map(|value| value.as_bytes()),
        second.map(|value| value.as_bytes()),
    ) {
        return Err(Box::new(error::field(
            "Idempotency-Key",
            "invalid_idempotency_key",
            "Supply exactly one retained idempotency key.",
        )));
    }
    let key = crate::replay_rules::control_key(first.and_then(|value| value.to_str().ok()))
        .ok_or_else(|| {
            Box::new(error::field(
                "Idempotency-Key",
                "invalid_idempotency_key",
                "Idempotency-Key must contain 1 to 256 bytes without control characters.",
            ))
        })?;
    use crate::replay_rules::{control_coordinates, ControlCoordinates};
    let field = match control_coordinates(
        request.turn_sequence,
        request.expected_agent_revision,
        &agent_id,
        &response_id,
    ) {
        ControlCoordinates::Turn => Some((
            "turn_sequence",
            "invalid_control_observation",
            "Use a positive signed-64-bit value from the controls observation.",
        )),
        ControlCoordinates::Revision => Some((
            "expected_agent_revision",
            "invalid_control_observation",
            "Use a positive signed-64-bit value from the controls observation.",
        )),
        ControlCoordinates::Agent => Some((
            "agent_id",
            "invalid_control_target",
            "The target identifier is invalid.",
        )),
        ControlCoordinates::Response => Some((
            "response_id",
            "invalid_control_target",
            "The target identifier is invalid.",
        )),
        ControlCoordinates::Accepted => None,
    };
    if let Some((field, code, message)) = field {
        return Err(Box::new(error::field(field, code, message)));
    }
    let command = match request.command {
        V2ResponseControlCommand::Cancel {} => AgentCommand::Interrupt,
        V2ResponseControlCommand::Steer { text } => AgentCommand::Steer {
            input: AgentInput::text(text),
        },
        V2ResponseControlCommand::ResolveApproval {
            approval_id,
            decision,
        } => AgentCommand::AnswerApproval {
            approval_id,
            decision: decision.into(),
        },
    }
    .canonical()
    .map_err(|_| {
        Box::new(error::field(
            "command",
            "invalid_control_request",
            "Control text or approval identity is invalid.",
        ))
    })?;
    Ok(TargetedControlSubmission {
        agent_id: AgentId(agent_id),
        target: TargetedResponse {
            response_id: AgentResponseId(response_id),
            turn_sequence: request.turn_sequence,
        },
        expected_agent_revision: request.expected_agent_revision,
        command,
        idempotency_key: key.to_owned(),
    })
}

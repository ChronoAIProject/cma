//! Durable admission and bounded observation shared by legacy stream adapters.
use std::time::Duration;

use axum::{
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Response},
};
use layer2_core::{ids::AgentCommandId, sandbox::agent_io::*, AgentId};

use crate::{
    identity_custody::{
        command_inputs, legacy_command_binding, legacy_command_key, legacy_command_source,
        required_observation, CommandInputRefusal, LegacyCommandBinding, LegacyCommandKey,
        LegacyCommandReceipt, LegacyCommandSource,
    },
    rest::instance_problem::InstanceProblem,
    AgentConversationState, AuthenticatedResourceCaller,
};

#[path = "commands/errors.rs"]
mod errors;
pub use errors::{admission_failure, receipt_headers};

pub async fn no_store_receipt(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

pub struct BoundCommand {
    pub receipt: CommandReceiptView,
    pub turn: u64,
    pub operation_sequence: u64,
    pub resource: AuthenticatedResourceCaller,
}

// formal: core — Select the exact header or generated key, then validate the selected bytes via the shared ledger. | HeaderMap and UUID generation | identity_custody::legacy_command_key
pub fn submission(
    agent_id: AgentId,
    command: AgentCommand,
    headers: &HeaderMap,
) -> Result<CommandSubmission, Box<Response>> {
    let count = headers.get_all("idempotency-key").iter().count();
    let first = headers.get("idempotency-key").map(HeaderValue::to_str);
    let key = match legacy_command_key(count, first) {
        LegacyCommandKey::Generate => AgentCommandId::generate().to_string(),
        LegacyCommandKey::Retain(key) => key.to_owned(),
        LegacyCommandKey::Refuse => return Err(Box::new(errors::invalid_key())),
    };
    command_key_digest(&key).map_err(|_| Box::new(errors::invalid_key()))?;
    Ok(CommandSubmission {
        agent_id,
        command,
        idempotency_key: key,
        expected_agent_revision: None,
        requested_model: None,
    })
}

// formal: core — Render the proved source decision as a legacy response or service input. | identity_custody::legacy_command_source
fn submission_source(actor: &AgentActor) -> Result<CommandSubmissionSource, Box<Response>> {
    match legacy_command_source(actor) {
        Some(LegacyCommandSource::UserInterface) => Ok(CommandSubmissionSource::UserInterface),
        Some(LegacyCommandSource::Api) => Ok(CommandSubmissionSource::Api),
        None => Err(Box::new(InstanceProblem::Forbidden.into_response())),
    }
}

// formal: no decision — Borrow all six public receipt fields unchanged.
fn receipt_identity(receipt: &CommandReceiptView) -> LegacyCommandReceipt<'_> {
    LegacyCommandReceipt {
        command_id: receipt.command_id.as_str(),
        agent_id: receipt.agent_id.as_str(),
        response_id: receipt.response_id.as_ref().map(|id| id.as_str()),
        admitted_at: receipt.admitted_at.as_str(),
        agent_order: receipt.agent_order,
        event_cursor: receipt.event_cursor,
    }
}

// formal: core — Render the selected missing command input with its existing problem. | identity_custody::command_inputs
fn command_input_failure(refusal: CommandInputRefusal) -> Box<Response> {
    Box::new(match refusal {
        CommandInputRefusal::MissingCredential => admission_failure(
            CommandAdmissionError::Authority(CommandAuthorizationError::Revoked),
        ),
        CommandInputRefusal::MissingService => InstanceProblem::Unavailable.into_response(),
    })
}

// formal: core — Require the resource and selected command inputs before querying its authorized receipt. | AgentCommandService async port | identity_custody::required_observation, identity_custody::command_inputs, identity_custody::legacy_command_source
pub async fn lookup_admitted(
    state: &AgentConversationState,
    resource: Option<AuthenticatedResourceCaller>,
    submission: CommandSubmission,
) -> Result<Option<CommandStatusView>, Box<Response>> {
    let resource = required_observation(resource, crate::auth::NotAuthenticated)
        .map_err(|refusal| Box::new(refusal.into_response()))?;
    let (credential, service) =
        command_inputs(resource.credential.as_ref(), state.commands.as_ref())
            .map_err(command_input_failure)?;
    let is_message = matches!(submission.command, AgentCommand::Message { .. });
    service
        .lookup_admitted(
            &resource.context,
            credential.value(),
            submission_source(&resource.context.actor)?,
            submission,
        )
        .await
        .map_err(|error| Box::new(errors::admission_failure_for_command(error, is_message)))
}

// formal: core — Admit with the retained custody, then require the original receipt and both sequences before observing terminal status. | Tokio task and clock, AgentCommandService async port | identity_custody::required_observation, identity_custody::command_inputs, identity_custody::legacy_command_source, identity_custody::legacy_command_binding
pub async fn admit_and_wait(
    state: &AgentConversationState,
    resource: Option<AuthenticatedResourceCaller>,
    submission: CommandSubmission,
) -> Result<BoundCommand, Box<Response>> {
    let resource = required_observation(resource, crate::auth::NotAuthenticated)
        .map_err(|refusal| Box::new(refusal.into_response()))?;
    let (credential, service) =
        command_inputs(resource.credential.as_ref(), state.commands.as_ref())
            .map_err(command_input_failure)?;
    let service = service.clone();
    let source = submission_source(&resource.context.actor)?;
    let command = submission.command.clone();
    let is_message = matches!(command, AgentCommand::Message { .. });
    let task_service = service.clone();
    let task_context = resource.context.clone();
    let task_credential = credential.clone();
    // Reserve to completion even when the HTTP future is dropped. The worker
    // owns readiness and execution; no stream observer runs in this task.
    let admitted = tokio::spawn(ApprovalOrigin::retain(crate::request_custody::hold(
        layer2_core::diagnostic_context::DiagnosticContext::current().scope(async move {
            task_service
                .admit(&task_context, task_credential.value(), source, submission)
                .await
        }),
    )))
    .await
    .map_err(|error| {
        tracing::error!(%error, "legacy protocol command admission task failed");
        Box::new(InstanceProblem::Unavailable.into_response())
    })?
    .map_err(|error| Box::new(errors::admission_failure_for_command(error, is_message)))?;
    let receipt = admitted.receipt;
    let observe = async {
        loop {
            let view = service
                .command_projection(
                    &resource.context,
                    Some(credential.value()),
                    &receipt.command_id,
                )
                .await
                .map_err(admission_failure)?;
            match legacy_command_binding(
                receipt_identity(&receipt),
                receipt_identity(&view.status.receipt),
                view.status.turn_sequence,
                view.operation_sequence,
            ) {
                LegacyCommandBinding::WrongReceipt => {
                    return Err(InstanceProblem::Unavailable.into_response());
                }
                LegacyCommandBinding::Bound(turn, operation) => return Ok((turn, operation)),
                LegacyCommandBinding::Unbound => {}
            }
            if view.status.status.is_terminal() {
                return Err(errors::unbound_failure(&command, &view.status));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let (turn, operation_sequence) =
        match tokio::time::timeout(Duration::from_secs(600), observe).await {
            Ok(Ok(binding)) => binding,
            Ok(Err(response)) => return Err(Box::new(receipt_headers(response, &receipt))),
            Err(_) => {
                return Err(Box::new(receipt_headers(
                    errors::observation_timeout(),
                    &receipt,
                )))
            }
        };
    Ok(BoundCommand {
        receipt,
        turn,
        operation_sequence,
        resource,
    })
}

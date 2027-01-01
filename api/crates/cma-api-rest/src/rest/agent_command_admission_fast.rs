//! Folded and direct single-transaction command admission fast paths.

use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use axum::response::{IntoResponse, Response};
use layer2_core::account_deletion::AccountDeletionError;
use layer2_core::resource_access::{AuthorizedResource, CallerContext};
use cma_conversation_service::agent_command_service::{
    AgentCommandService, CommandAdmissionError, CommandSubmission, CommandSubmissionSource,
    DirectPersonalAdmission, DirectPersonalRequest,
};
use layer2_core::sandbox::agent_io::{AgentCommand, AgentContent, OuterOperationCompletion};
use layer2_core::OperationClaim;

pub(super) struct DirectPersonalAttempt<'a> {
    pub service: &'a AgentCommandService,
    pub context: &'a CallerContext,
    pub credential: &'a str,
    pub source: CommandSubmissionSource,
    pub submission: CommandSubmission,
    pub claim: OperationClaim,
    pub key_sha256: String,
}

pub(super) struct FoldedAttempt<'a> {
    pub service: &'a AgentCommandService,
    pub authorized: AuthorizedResource,
    pub context: &'a CallerContext,
    pub credential: &'a str,
    pub source: CommandSubmissionSource,
    pub submission: CommandSubmission,
    pub claim: OperationClaim,
    pub key_sha256: String,
}

pub(super) async fn try_direct_personal_admission(
    attempt: DirectPersonalAttempt<'_>,
) -> Option<Response> {
    let (response, outcome) = match super::super::idempotency::encode_response(super::accepted(
        &attempt.submission.command,
    ))
    .await
    {
        Ok(recorded) => recorded,
        Err(error) => return Some(super::super::RequestFailure::from(error).into_response()),
    };
    let result = Box::pin(
        attempt
            .service
            .try_admit_direct_personal(DirectPersonalRequest {
                context: attempt.context,
                credential: attempt.credential,
                source: attempt.source,
                submission: attempt.submission,
                claim: attempt.claim,
                outcome,
                expected_key_sha256: attempt.key_sha256,
            }),
    )
    .await;
    match result {
        Ok(DirectPersonalAdmission::Committed(_)) => Some(response),
        Ok(DirectPersonalAdmission::AccountDeletionInProgress) => {
            Some(account_deletion_in_progress_response())
        }
        Ok(DirectPersonalAdmission::Fallback) => None,
        Err(error) => {
            if let Err(standing_error) = Box::pin(
                attempt
                    .service
                    .require_opening_standing(&attempt.context.caller.subject, None),
            )
            .await
            {
                return Some(super::admission_problem(CommandAdmissionError::Access(
                    standing_error,
                )));
            }
            Some(super::admission_problem(error))
        }
    }
}

pub(super) async fn try_folded_admission(attempt: FoldedAttempt<'_>) -> Option<Response> {
    let (response, outcome) = match super::super::idempotency::encode_response(super::accepted(
        &attempt.submission.command,
    ))
    .await
    {
        Ok(recorded) => recorded,
        Err(error) => return Some(super::super::RequestFailure::from(error).into_response()),
    };
    let completion =
        OuterOperationCompletion::new_fresh_insert(attempt.claim, outcome, attempt.key_sha256);
    let admission = Box::pin(attempt.service.admit_authorized(
        attempt.authorized,
        attempt.context,
        attempt.credential,
        attempt.source,
        attempt.submission,
        false,
    ));
    let result = layer2_core::sandbox::agent_io::scope_outer_operation_completion(
        completion.clone(),
        admission,
    )
    .await;
    match result {
        Ok(_) if completion.is_sealed() => Some(response),
        Ok(_) => None,
        Err(_) if completion.needs_fallback() => None,
        Err(
            CommandAdmissionError::Authority(_)
            | CommandAdmissionError::Input(_)
            | CommandAdmissionError::ModelMismatch,
        ) if !completion.was_reservation_attempted() => None,
        Err(error) => Some(super::admission_problem(error)),
    }
}

pub(super) fn command_prevalidates(command: &AgentCommand) -> bool {
    let Ok(canonical) = command.canonical() else {
        return false;
    };
    match canonical {
        AgentCommand::Message { input, .. } | AgentCommand::Steer { input } => !input
            .content
            .iter()
            .any(|item| matches!(item, AgentContent::Attachment { .. })),
        AgentCommand::Interrupt | AgentCommand::AnswerApproval { .. } => true,
    }
}

fn account_deletion_in_progress_response() -> Response {
    let mut response = super::super::account_deletion_problem(AccountDeletionError::InProgress);
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

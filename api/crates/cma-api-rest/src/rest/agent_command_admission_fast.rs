//! Folded and direct single-transaction command admission fast paths.

use crate::agent_admission_rules::{
    agent_direct_refusal, agent_direct_reply, agent_folded_read_reservation, agent_folded_reply,
    DirectAdmissionOutcome, DirectAdmissionReply, FoldedAdmission, FoldedRefusalKind,
};
use axum::response::{IntoResponse, Response};
use layer2_core::account_deletion::AccountDeletionError;
use layer2_core::resource_access::{AuthorizedResource, CallerContext};
use layer2_core::sandbox::agent_io::{
    AgentCommand, AgentCommandService, AgentContent, CommandAdmissionError, CommandSubmission,
    CommandSubmissionSource, DirectPersonalAdmission, DirectPersonalRequest,
    OuterOperationCompletion,
};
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

// formal: core — Return the prepared response for a committed attempt and apply the distinct deletion, fallback or standing-check action. | agent_admission_rules::agent_direct_reply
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
    let result = result.map(|outcome| match outcome {
        DirectPersonalAdmission::Committed(_) => DirectAdmissionOutcome::Committed,
        DirectPersonalAdmission::AccountDeletionInProgress => {
            DirectAdmissionOutcome::AccountDeletionInProgress
        }
        DirectPersonalAdmission::Fallback => DirectAdmissionOutcome::Fallback,
    });
    match agent_direct_reply(response, result) {
        DirectAdmissionReply::Acknowledge(response) => Some(response),
        DirectAdmissionReply::AccountDeletionInProgress => {
            Some(account_deletion_in_progress_response())
        }
        DirectAdmissionReply::Fallback => None,
        DirectAdmissionReply::CheckStanding(error) => {
            let standing = Box::pin(
                attempt
                    .service
                    .require_opening_standing(&attempt.context.caller.subject, None),
            )
            .await
            .map_err(CommandAdmissionError::Access);
            Some(super::admission_problem(agent_direct_refusal(
                error, standing,
            )))
        }
    }
}

// formal: core — Return the exact sealed reply, fallback or refusal after the folded attempt. | agent_admission_rules::agent_folded_reply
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
    let observed = match result {
        Ok(_) => FoldedAdmission::Succeeded {
            sealed: completion.is_sealed(),
        },
        Err(error) => {
            let fallback_reported = completion.needs_fallback();
            let kind = match &error {
                CommandAdmissionError::Authority(_) => FoldedRefusalKind::Authority,
                CommandAdmissionError::Input(_) => FoldedRefusalKind::Input,
                CommandAdmissionError::ModelMismatch => FoldedRefusalKind::ModelMismatch,
                CommandAdmissionError::Access(_) | CommandAdmissionError::Ledger(_) => {
                    FoldedRefusalKind::Other
                }
            };
            let reservation_attempted = agent_folded_read_reservation(kind, fallback_reported)
                .then(|| completion.was_reservation_attempted());
            FoldedAdmission::Failed {
                error,
                fallback_reported,
                reservation_attempted,
            }
        }
    };
    match agent_folded_reply(response, observed) {
        Ok(reply) => reply,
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

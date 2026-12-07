//! V1 compatibility around the common command ledger. The original operation
//! receipt wins; an ambiguous pre-migration intent never authorizes new work.
use std::time::{Duration, SystemTime};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::account_deletion::OpeningAccountStanding;
use layer2_core::sandbox::agent_io::{
    AgentActor, AgentCommand, CommandAdmissionError, CommandAuthorizationError, CommandLedgerError,
    CommandSubmission, CommandSubmissionSource,
};
use layer2_core::{AgentId, OperationClaim};
use sha2::{Digest, Sha256};

const COMMAND_EXECUTION_LEASE: Duration = Duration::from_secs(2 * 60);

use super::{
    agent_openapi_shapes::InputAcceptedView,
    agents::AgentRoutesState,
    idempotency::{Idempotency, IdempotencyKey, IdempotencyProblem, RequestBody},
    instance_problem::InstanceProblem,
    resource_access_problem::ResourceProblem,
    BodyProblem,
};
use crate::AuthenticatedResourceCaller;

#[cfg(test)]
#[path = "agent_command_admission_tests.rs"]
mod tests;

pub(super) struct AdmissionCaller<'a> {
    pub resource: Option<AuthenticatedResourceCaller>,
    pub opening: Option<&'a OpeningAccountStanding>,
}

pub(super) async fn with_body<T>(
    state: &AgentRoutesState,
    caller: AdmissionCaller<'_>,
    key: IdempotencyKey,
    operation: String,
    agent_id: AgentId,
    body: Result<RequestBody<T>, BodyProblem>,
    command: impl FnOnce(T) -> AgentCommand,
) -> Response {
    let (body, fingerprint) = match body {
        Ok(body) => body.into_parts(),
        Err(error) => return error.into_response(),
    };
    execute(
        state,
        caller,
        key,
        operation,
        agent_id,
        body.map(command),
        fingerprint,
    )
    .await
}

pub(super) async fn without_body(
    state: &AgentRoutesState,
    caller: AdmissionCaller<'_>,
    key: IdempotencyKey,
    operation: String,
    agent_id: AgentId,
    command: AgentCommand,
) -> Response {
    execute(
        state,
        caller,
        key,
        operation,
        agent_id,
        Ok(command),
        Sha256::digest([]).into(),
    )
    .await
}

async fn execute(
    state: &AgentRoutesState,
    caller: AdmissionCaller<'_>,
    key: IdempotencyKey,
    operation: String,
    agent_id: AgentId,
    command: Result<AgentCommand, BodyProblem>,
    fingerprint: [u8; 32],
) -> Response {
    let AdmissionCaller { resource, opening } = caller;
    let Some(resource) = resource else {
        return crate::auth::NotAuthenticated.into_response();
    };
    let Some(credential) = resource.credential.as_ref() else {
        return admission_problem(CommandAdmissionError::Authority(
            CommandAuthorizationError::Revoked,
        ));
    };
    let key = match key.required() {
        Ok(key) => key,
        Err(error) => return error.into_response(),
    };
    let Some(service) = &state.commands else {
        return InstanceProblem::Unavailable.into_response();
    };
    // The adapter owns this namespace and source; neither is copied from JSON.
    let submission = command.as_ref().ok().map(|command| CommandSubmission {
        agent_id,
        command: command.clone(),
        idempotency_key: legacy_key(&operation, &key),
        expected_agent_revision: None,
        requested_model: None,
    });
    let source = match resource.context.actor {
        AgentActor::Human { .. } => CommandSubmissionSource::UserInterface,
        AgentActor::Api {
            delegation_id: None,
            ..
        } => CommandSubmissionSource::Api,
        _ => return InstanceProblem::Forbidden.into_response(),
    };
    let mut authorized = match &submission {
        Some(submission) => match Box::pin(service.authorize_intent_opening(
            &resource.context,
            credential.value(),
            &submission.agent_id,
            &submission.command,
            opening,
        ))
        .await
        {
            Ok(authorized) => Some(authorized),
            Err(error) => return admission_problem(error),
        },
        None => {
            if let Err(error) =
                layer2_core::resource_access::ResourceAccessService::require_deferred_opening_standing(
                    &resource.context.caller.subject,
                )
                .await
            {
                return admission_problem(CommandAdmissionError::Access(error));
            }
            None
        }
    };
    if service.supports_folded_outer_claim()
        && state.operation_records.supports_folded_command_claim()
    {
        if let (Ok(cmd), Some(sub)) = (&command, &submission) {
            if let Some(key_sha256) = command_prevalidates(cmd)
                .then(|| layer2_core::sandbox::agent_io::command_key_digest(&sub.idempotency_key))
                .and_then(Result::ok)
            {
                let claim = OperationClaim::new(
                    resource.context.caller.subject.clone(),
                    operation.clone(),
                    key.value().expect("required key").to_owned(),
                    fingerprint,
                    SystemTime::now() + COMMAND_EXECUTION_LEASE,
                    super::idempotency::RETENTION,
                );
                let fast_authorized = authorized.take().expect("valid command was authorized");
                if let Some(response) = Box::pin(try_folded_admission(FoldedAttempt {
                    service,
                    authorized: fast_authorized,
                    context: &resource.context,
                    credential: credential.value(),
                    source,
                    submission: sub.clone(),
                    claim,
                    key_sha256,
                }))
                .await
                {
                    return response;
                }
            }
        }
    }
    let guard = match Idempotency::begin_recoverable(
        key,
        state.operation_records.clone(),
        &resource.context.caller,
        operation,
        fingerprint,
    )
    .await
    {
        Ok(Idempotency::Replay(response)) | Err(response) => {
            if let Some(submission) = submission.as_ref() {
                let fence_result = match authorized.as_ref() {
                    Some(authorized) => {
                        Box::pin(service.fence_intent(
                            authorized,
                            &submission.agent_id,
                            &submission.command,
                        ))
                        .await
                    }
                    None => Box::pin(service.authorize_intent_opening(
                        &resource.context,
                        credential.value(),
                        &submission.agent_id,
                        &submission.command,
                        None,
                    ))
                    .await
                    .map(|_| ()),
                };
                if let Err(error) = fence_result {
                    return admission_problem(error);
                }
            }
            return response;
        }
        Ok(guard) => guard,
    };
    let command = match command {
        Ok(command) => command,
        Err(error) => {
            return match guard {
                Idempotency::Fenced(problem) => problem.into_response(),
                guard => guard.finish(Err::<Response, _>(error)).await,
            }
        }
    };
    let submission = submission.expect("valid command");
    let authorized = match authorized {
        Some(authorized) => authorized,
        None => match Box::pin(service.authorize_intent_opening(
            &resource.context,
            credential.value(),
            &submission.agent_id,
            &submission.command,
            None,
        ))
        .await
        {
            Ok(authorized) => authorized,
            Err(error) => return admission_problem(error),
        },
    };
    if let Idempotency::Fenced(problem) = guard {
        return match Box::pin(service.lookup_admitted_authorized(
            authorized,
            &resource.context,
            credential.value(),
            source,
            submission,
        ))
        .await
        {
            Ok(Some(_)) => accepted(&command),
            Ok(None) => problem.into_response(),
            Err(error) => admission_problem(error),
        };
    }
    let lookup_first = matches!(
        guard,
        Idempotency::Acquired {
            replaced_expired: true,
            ..
        }
    );
    let preencoded = if let Some(claim) = guard.claim() {
        let (response, outcome) =
            match super::idempotency::encode_response(accepted(&command)).await {
                Ok(recorded) => recorded,
                Err(error) => return super::RequestFailure::from(error).into_response(),
            };
        let completion =
            layer2_core::sandbox::agent_io::command_key_digest(&submission.idempotency_key)
                .ok()
                .map(|key_sha256| {
                    layer2_core::sandbox::agent_io::OuterOperationCompletion::new(
                        claim.clone(),
                        outcome.clone(),
                        key_sha256,
                    )
                });
        Some((response, outcome, completion))
    } else {
        None
    };
    let scoped = preencoded
        .as_ref()
        .and_then(|(_, _, completion)| completion.clone());
    let admit = Box::pin(service.admit_authorized(
        authorized,
        &resource.context,
        credential.value(),
        source,
        submission,
        lookup_first,
    ));
    let result = match scoped {
        Some(completion) => {
            layer2_core::sandbox::agent_io::scope_outer_operation_completion(completion, admit)
                .await
        }
        None => admit.await,
    };
    match result {
        Ok(_) => match preencoded {
            Some((response, _, Some(completion))) if completion.is_sealed() => {
                guard.mark_completed();
                response
            }
            Some((response, outcome, _)) => guard.finish_encoded(response, outcome).await,
            None => guard.finish(Ok::<_, Response>(accepted(&command))).await,
        },
        // An authority fence can fail after durable reservation. Keep the outer
        // intent recoverable; never seal that uncertainty as a failed receipt.
        Err(error) => admission_problem(error),
    }
}

struct FoldedAttempt<'a> {
    service: &'a layer2_core::sandbox::agent_io::AgentCommandService,
    authorized: layer2_core::resource_access::AuthorizedResource,
    context: &'a layer2_core::resource_access::CallerContext,
    credential: &'a str,
    source: CommandSubmissionSource,
    submission: CommandSubmission,
    claim: OperationClaim,
    key_sha256: String,
}

async fn try_folded_admission(attempt: FoldedAttempt<'_>) -> Option<Response> {
    let (response, outcome) =
        match super::idempotency::encode_response(accepted(&attempt.submission.command)).await {
            Ok(recorded) => recorded,
            Err(error) => return Some(super::RequestFailure::from(error).into_response()),
        };
    let completion = layer2_core::sandbox::agent_io::OuterOperationCompletion::new_fresh_insert(
        attempt.claim,
        outcome,
        attempt.key_sha256,
    );
    let admit = Box::pin(attempt.service.admit_authorized(
        attempt.authorized,
        attempt.context,
        attempt.credential,
        attempt.source,
        attempt.submission,
        false,
    ));
    let result =
        layer2_core::sandbox::agent_io::scope_outer_operation_completion(completion.clone(), admit)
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
        Err(error) => Some(admission_problem(error)),
    }
}

fn command_prevalidates(command: &AgentCommand) -> bool {
    let Ok(canonical) = command.canonical() else {
        return false;
    };
    match canonical {
        AgentCommand::Message { input, .. } | AgentCommand::Steer { input } => {
            !input.content.iter().any(|item| {
                matches!(
                    item,
                    layer2_core::sandbox::agent_io::AgentContent::Attachment { .. }
                )
            })
        }
        AgentCommand::Interrupt | AgentCommand::AnswerApproval { .. } => true,
    }
}

fn legacy_key(operation: &str, key: &IdempotencyKey) -> String {
    format!(
        "cma-rest-agent-v1:{}",
        key.confirmation_hash(operation).expect("required key")
    )
}

fn accepted(command: &AgentCommand) -> Response {
    if matches!(command, AgentCommand::Message { .. }) {
        // This is the immutable admission outcome even if a worker finished
        // before the caller recovered its receipt.
        (
            StatusCode::ACCEPTED,
            Json(InputAcceptedView { queued: true }),
        )
            .into_response()
    } else {
        StatusCode::ACCEPTED.into_response()
    }
}

fn admission_problem(error: CommandAdmissionError) -> Response {
    match error {
        CommandAdmissionError::Ledger(CommandLedgerError::SessionCapacityUnavailable) => {
            InstanceProblem::SessionCapacityUnavailable.into_response()
        }
        CommandAdmissionError::Ledger(CommandLedgerError::AdmissionPaused) => {
            InstanceProblem::AdmissionPaused.into_response()
        }
        CommandAdmissionError::Ledger(CommandLedgerError::Budget(reason)) => {
            InstanceProblem::Budget(reason).into_response()
        }
        CommandAdmissionError::Ledger(CommandLedgerError::OwnerBudgetExhausted { reset_at }) => {
            crate::model_budget_problem::owner_exhausted(reset_at)
        }
        CommandAdmissionError::Access(error) => ResourceProblem(error).into_response(),
        CommandAdmissionError::Input(error) => InstanceProblem::from(error).into_response(),
        CommandAdmissionError::Authority(CommandAuthorizationError::Revoked) => {
            InstanceProblem::Forbidden.into_response()
        }
        CommandAdmissionError::Authority(CommandAuthorizationError::RenewalRequired) => {
            super::problem_response(
                StatusCode::UNAUTHORIZED,
                super::problem_document(
                    StatusCode::UNAUTHORIZED,
                    "session_renewal_required",
                    "Refresh your sign-in, then retry with the same idempotency key.",
                    "session_renewal_required",
                ),
            )
        }
        CommandAdmissionError::Ledger(CommandLedgerError::IdempotencyConflict) => {
            IdempotencyProblem::Reused.into_response()
        }
        CommandAdmissionError::Ledger(CommandLedgerError::NotFound) => {
            InstanceProblem::AgentNotFound.into_response()
        }
        CommandAdmissionError::Ledger(CommandLedgerError::NotAdmissible) => {
            InstanceProblem::AgentNotReady.into_response()
        }
        CommandAdmissionError::Ledger(CommandLedgerError::QueueFull) => {
            InstanceProblem::MessageQueueFull { limit: 64 }.into_response()
        }
        CommandAdmissionError::Ledger(CommandLedgerError::Invalid)
        | CommandAdmissionError::ModelMismatch => InstanceProblem::InvalidRequest.into_response(),
        CommandAdmissionError::Ledger(
            CommandLedgerError::Conflict
            | CommandLedgerError::KnownAborted
            | CommandLedgerError::StaleClaim,
        ) => InstanceProblem::OperationInFlight.into_response(),
        CommandAdmissionError::Ledger(
            CommandLedgerError::Corrupt
            | CommandLedgerError::Unavailable
            | CommandLedgerError::ControlBusy,
        )
        | CommandAdmissionError::Authority(CommandAuthorizationError::Unavailable) => {
            InstanceProblem::Unavailable.into_response()
        }
    }
}

#[cfg(test)]
mod session_capacity_tests {
    use super::*;

    #[tokio::test]
    async fn session_capacity_refusals_keep_the_rest_problem_contract() {
        for response in [
            admission_problem(CommandAdmissionError::Ledger(
                CommandLedgerError::SessionCapacityUnavailable,
            )),
            admission_problem(CommandAdmissionError::Input(
                layer2_core::sandbox::AgentOperationError::SessionCapacityUnavailable,
            )),
        ] {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "60");
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], "session_capacity_unavailable");
            assert_eq!(
                body["detail"],
                layer2_core::admission::CapacityKind::ActiveSessions.guidance()
            );
            assert_eq!(body.as_object().unwrap().len(), 5);
        }
    }
}

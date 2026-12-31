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
    AgentCommand, CommandAdmissionError, CommandAuthorizationError, CommandLedgerError,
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
use crate::{
    agent_admission_rules::{
        agent_accepted_body, agent_body_intake, agent_command_step, agent_completion,
        agent_fenced_reply, agent_lookup_before_admit, agent_outer_completion, agent_receipt_step,
        AgentBodyIntake, AgentCommandStep, AgentCompletion, AgentReceiptStep, FencedAdmissionReply,
    },
    idempotency_guard::legacy_guard,
    identity_custody::{legacy_command_source, required_observation, LegacyCommandSource},
    AuthenticatedResourceCaller,
};

#[path = "agent_command_admission_fast.rs"]
mod fast;

#[cfg(test)]
#[path = "agent_command_admission_tests.rs"]
mod tests;

pub(super) struct AdmissionCaller<'a> {
    pub resource: Option<AuthenticatedResourceCaller>,
    pub opening: Option<&'a OpeningAccountStanding>,
}

// formal: core — Recheck the original caller’s standing before reporting a decoder refusal. | agent_admission_rules::agent_body_intake
pub(super) async fn with_body<T>(
    state: &AgentRoutesState,
    caller: AdmissionCaller<'_>,
    key: IdempotencyKey,
    operation: String,
    agent_id: AgentId,
    body: Result<RequestBody<T>, BodyProblem>,
    command: impl FnOnce(T) -> AgentCommand,
) -> Response {
    let (body, fingerprint) =
        match agent_body_intake(body, caller.resource.as_ref(), state.commands.as_ref()) {
            AgentBodyIntake::DecodeSucceeded(body) => body.into_parts(),
            AgentBodyIntake::RefuseDecode(error) => return error.into_response(),
            AgentBodyIntake::CheckStanding(error, resource, service) => {
                if let Err(standing_error) = service
                    .require_opening_standing(&resource.context.caller.subject, caller.opening)
                    .await
                {
                    return admission_problem(CommandAdmissionError::Access(standing_error));
                }
                return error.into_response();
            }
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
    let resource = match required_observation(resource, crate::auth::NotAuthenticated) {
        Ok(resource) => resource,
        Err(refusal) => return refusal.into_response(),
    };
    let credential = match required_observation(
        resource.credential.as_ref(),
        CommandAuthorizationError::Revoked,
    ) {
        Ok(credential) => credential,
        Err(refusal) => return admission_problem(CommandAdmissionError::Authority(refusal)),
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
    let source = match legacy_command_source(&resource.context.actor) {
        Some(LegacyCommandSource::UserInterface) => CommandSubmissionSource::UserInterface,
        Some(LegacyCommandSource::Api) => CommandSubmissionSource::Api,
        None => return InstanceProblem::Forbidden.into_response(),
    };
    if service.supports_direct_personal_admission()
        && state.operation_records.supports_folded_command_claim()
    {
        if let (Ok(cmd), Some(sub)) = (&command, &submission) {
            if let Some(key_sha256) = fast::command_prevalidates(cmd)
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
                if let Some(response) = Box::pin(fast::try_direct_personal_admission(
                    fast::DirectPersonalAttempt {
                        service,
                        context: &resource.context,
                        credential: credential.value(),
                        source,
                        submission: sub.clone(),
                        claim,
                        key_sha256,
                    },
                ))
                .await
                {
                    return response;
                }
            }
        }
    }
    let mut authorized =
        match required_observation(submission.as_ref(), &resource.context.caller.subject) {
            Ok(submission) => match Box::pin(service.authorize_intent_opening(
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
            Err(subject) => {
                if let Err(error) = service.require_opening_standing(subject, opening).await {
                    return admission_problem(CommandAdmissionError::Access(error));
                }
                None
            }
        };
    if service.supports_folded_outer_claim()
        && state.operation_records.supports_folded_command_claim()
    {
        if let (Ok(cmd), Some(sub)) = (&command, &submission) {
            if let Some(key_sha256) = fast::command_prevalidates(cmd)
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
                if let Some(response) = Box::pin(fast::try_folded_admission(fast::FoldedAttempt {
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
    let observed = Idempotency::begin_recoverable(
        key,
        state.operation_records.clone(),
        &resource.context.caller,
        operation,
        fingerprint,
    )
    .await;
    let guard = match agent_receipt_step(observed, submission.as_ref(), authorized.as_ref()) {
        AgentReceiptStep::Continue(guard) => guard,
        AgentReceiptStep::Return(response) => return response,
        AgentReceiptStep::Refence(response, submission, authorized) => {
            if let Err(error) = Box::pin(service.fence_intent(
                authorized,
                &submission.agent_id,
                &submission.command,
            ))
            .await
            {
                return admission_problem(error);
            }
            return response;
        }
        AgentReceiptStep::Reauthorize(response, submission) => {
            if let Err(error) = Box::pin(service.authorize_intent_opening(
                &resource.context,
                credential.value(),
                &submission.agent_id,
                &submission.command,
                None,
            ))
            .await
            {
                return admission_problem(error);
            }
            return response;
        }
    };
    let (guard, command) = match agent_command_step(guard, command) {
        AgentCommandStep::Execute(guard, command) => (guard, command),
        AgentCommandStep::ReturnFence(problem) => return problem.into_response(),
        AgentCommandStep::FinishDecodeRefusal(guard, error) => {
            return guard.finish(Err::<Response, _>(error)).await;
        }
    };
    let submission = submission.expect("valid command");
    let authorized = match required_observation(authorized, &submission) {
        Ok(authorized) => authorized,
        Err(submission) => match Box::pin(service.authorize_intent_opening(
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
    let guard = match legacy_guard(guard) {
        Ok(guard) => guard,
        Err(problem) => {
            let lookup = Box::pin(service.lookup_admitted_authorized(
                authorized,
                &resource.context,
                credential.value(),
                source,
                submission,
            ))
            .await;
            return match agent_fenced_reply(problem, lookup) {
                FencedAdmissionReply::Acknowledge => accepted(&command),
                FencedAdmissionReply::ReturnFence(problem) => problem.into_response(),
                FencedAdmissionReply::RefuseLookup(error) => admission_problem(error),
            };
        }
    };
    let lookup_first = agent_lookup_before_admit(&guard);
    let preencoded = if let Some(claim) = guard.claim() {
        let (response, outcome) =
            match super::idempotency::encode_response(accepted(&command)).await {
                Ok(recorded) => recorded,
                Err(error) => return super::RequestFailure::from(error).into_response(),
            };
        let digest =
            layer2_core::sandbox::agent_io::command_key_digest(&submission.idempotency_key);
        let completion =
            agent_outer_completion(claim, &outcome, digest).map(|(claim, outcome, key_sha256)| {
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
    let admission = Box::pin(service.admit_authorized(
        authorized,
        &resource.context,
        credential.value(),
        source,
        submission,
        lookup_first,
    ));
    let result = match scoped {
        Some(completion) => {
            layer2_core::sandbox::agent_io::scope_outer_operation_completion(completion, admission)
                .await
        }
        None => admission.await,
    };
    let admission = result.map(|_| ());
    let encoded = if admission.is_ok() {
        preencoded.map(|(response, outcome, completion)| {
            let sealed = completion.is_some_and(|completion| completion.is_sealed());
            (response, outcome, sealed)
        })
    } else {
        None
    };
    match agent_completion(admission, encoded) {
        AgentCompletion::AlreadySealed(response) => {
            guard.mark_completed();
            response
        }
        AgentCompletion::RecordEncoded(response, outcome) => {
            guard.finish_encoded(response, outcome).await
        }
        AgentCompletion::RecordAcknowledgement => {
            guard.finish(Ok::<_, Response>(accepted(&command))).await
        }
        // A fence can fail after durable reservation. Keep that claim recoverable.
        AgentCompletion::LeaveRecoverable(error) => admission_problem(error),
    }
}

fn legacy_key(operation: &str, key: &IdempotencyKey) -> String {
    format!(
        "cma-rest-agent-v1:{}",
        key.confirmation_hash(operation).expect("required key")
    )
}

// formal: core — Render the original immutable 202 body for the Message command tag. | agent_admission_rules::agent_accepted_body
fn accepted(command: &AgentCommand) -> Response {
    match agent_accepted_body(matches!(command, AgentCommand::Message { .. })) {
        // This is the immutable admission outcome even if a worker finished
        // before the caller recovered its receipt.
        Some(queued) => (StatusCode::ACCEPTED, Json(InputAcceptedView { queued })).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

fn admission_problem(error: CommandAdmissionError) -> Response {
    match error {
        CommandAdmissionError::Ledger(
            reason @ CommandLedgerError::ApprovalRequiresExternalCaller,
        ) => {
            crate::conversation::failure(StatusCode::FORBIDDEN, reason.code(), &reason.to_string())
        }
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

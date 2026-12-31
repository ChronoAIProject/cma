use crate::replay_rules::{
    command_evidence, command_problem, funding_response, queue_response, CommandEvidence,
    CommandFault, CommandProblem, FundingFault, FundingResponse, QueueFault, QueueOperation,
    QueueResponse,
};
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::resource_access::{
    AccessError, MembershipError, ResourceAccessError, ResourceAccessStoreError,
};
use layer2_core::sandbox::{
    agent_io::{CommandAdmissionError, CommandAuthorizationError, CommandLedgerError},
    model_credit::FundingError,
    AgentOperationError, AgentReadError,
};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub(super) struct ResponsesV2ErrorEnvelope<'a> {
    error: ResponsesV2Error<'a>,
}

#[derive(Serialize, ToSchema)]
struct ResponsesV2Error<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    code: &'a str,
    message: &'a str,
    #[schema(required = true)]
    param: Option<&'a str>,
}

// formal: core — Select the HTTP error class and default retry delay from the actual status. | replay_rules::submission_envelope
pub(super) fn error(
    status: StatusCode,
    code: &str,
    message: &str,
    param: Option<&str>,
) -> Response {
    let (kind, retry) = crate::replay_rules::submission_envelope(status.as_u16());
    let mut response = (
        status,
        Json(ResponsesV2ErrorEnvelope {
            error: ResponsesV2Error {
                kind,
                code,
                message,
                param,
            },
        }),
    )
        .into_response();
    if let Some(retry) = retry {
        response
            .headers_mut()
            .insert("retry-after", axum::http::HeaderValue::from_static(retry));
    }
    response
}
// formal: no decision — Render the fixed field refusal.
pub(super) fn field(field: &str, code: &str, message: &str) -> Response {
    error(StatusCode::UNPROCESSABLE_ENTITY, code, message, Some(field))
}
// formal: no decision — Render the fixed missing refusal.
pub fn missing() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "response_not_found",
        "The requested response or conversation is unavailable.",
        None,
    )
}
// formal: no decision — Render the fixed unauthenticated refusal.
pub fn unauthenticated() -> Response {
    error(
        StatusCode::UNAUTHORIZED,
        "authentication_required",
        "A current authenticated request credential is required.",
        None,
    )
}
// formal: no decision — Render the fixed unavailable refusal.
pub(super) fn unavailable() -> Response {
    error(StatusCode::SERVICE_UNAVAILABLE, "response_unavailable", "The response cannot be observed right now. Retry with the same idempotency key or retrieve the admitted response.", None)
}

// formal: no decision — Render the fixed admission paused refusal.
pub(super) fn admission_paused() -> Response {
    let mut response = error(
        StatusCode::SERVICE_UNAVAILABLE,
        "admission_paused",
        layer2_core::admission::ADMISSION_PAUSED_GUIDANCE,
        None,
    );
    response
        .headers_mut()
        .insert("retry-after", "60".parse().unwrap());
    response
}

// formal: no decision — Render the fixed session capacity refusal.
pub(super) fn session_capacity() -> Response {
    let mut response = error(
        StatusCode::SERVICE_UNAVAILABLE,
        "session_capacity_unavailable",
        layer2_core::admission::CapacityKind::ActiveSessions.guidance(),
        None,
    );
    response
        .headers_mut()
        .insert("retry-after", "60".parse().unwrap());
    response
}

// formal: no decision — Render the fixed home capacity refusal.
pub(super) fn home_capacity() -> Response {
    let mut response = error(
        StatusCode::SERVICE_UNAVAILABLE,
        "sandbox_capacity_unavailable",
        layer2_core::admission::CapacityKind::RetainedHomes.guidance(),
        None,
    );
    response
        .headers_mut()
        .insert("retry-after", "60".parse().unwrap());
    response
}

// formal: core — Render the original binding-specific conflict, missing Agent, permanent refusal or retry. | replay_rules::binding_admission
pub(super) fn binding_admission(value: CommandAdmissionError) -> Response {
    use crate::replay_rules::{binding_admission, BindingAdmission, BindingAdmissionFailure};
    let failure = match &value {
        CommandAdmissionError::Ledger(CommandLedgerError::IdempotencyConflict) => {
            BindingAdmissionFailure::KeyConflict
        }
        CommandAdmissionError::Ledger(CommandLedgerError::NotFound) => {
            BindingAdmissionFailure::LedgerMissing
        }
        CommandAdmissionError::Access(ResourceAccessError::Access(AccessError::NotFound)) => {
            BindingAdmissionFailure::AccessMissing
        }
        CommandAdmissionError::Access(ResourceAccessError::Store(
            ResourceAccessStoreError::NotFound,
        )) => BindingAdmissionFailure::StoreMissing,
        CommandAdmissionError::Ledger(CommandLedgerError::NotAdmissible) => {
            BindingAdmissionFailure::NotAdmissible
        }
        CommandAdmissionError::Ledger(CommandLedgerError::Conflict) => {
            BindingAdmissionFailure::Conflict
        }
        CommandAdmissionError::Ledger(CommandLedgerError::KnownAborted) => {
            BindingAdmissionFailure::KnownAborted
        }
        _ => BindingAdmissionFailure::Other,
    };
    match binding_admission(failure) {
        BindingAdmission::KeyConflict => message_key_reused(),
        BindingAdmission::Missing => error(
            StatusCode::GONE,
            "partition_agent_missing",
            "The binding conversation's Agent is missing. Inspect the binding conversation mapping before reconnecting the channel.",
            Some("conversation"),
        ),
        BindingAdmission::NotAdmissible => error(
            StatusCode::CONFLICT,
            "partition_agent_unavailable",
            "The binding conversation's Agent cannot accept input. Inspect its lifecycle state before retrying.",
            Some("conversation"),
        ),
        // A concurrent Agent/lifecycle write invalidates the reservation snapshot.
        // Binding clients retry 429 with the same event and key under their bounded
        // provider retry policy. Permanent refusals remain distinct from capacity.
        BindingAdmission::Retry => error(
            StatusCode::TOO_MANY_REQUESTS,
            "agent_command_admission_conflict",
            "The Agent changed while admitting this event. Retry the same request and idempotency key.",
            None,
        ),
        BindingAdmission::Other => admission(value),
    }
}

// formal: no decision — Supply the fixed idempotency-key refusal.
pub(super) fn message_key_reused() -> Response {
    field(
        "Idempotency-Key",
        "agent_command_key_conflict",
        "This idempotency key already identifies different input.",
    )
}

// formal: core — Distinguish an observed retained message from an ordinary conflict or failed read. | replay_rules::retained_conflict
pub(super) fn retained_message_conflict(
    retained: Result<Option<layer2_core::sandbox::agent_io::AgentCommand>, CommandAdmissionError>,
) -> Response {
    use crate::replay_rules::{retained_conflict, RetainedConflict};
    match retained_conflict(retained.as_ref().map(Option::as_ref)) {
        RetainedConflict::KeyReused => message_key_reused(),
        RetainedConflict::OrdinaryConflict => {
            admission(CommandLedgerError::IdempotencyConflict.into())
        }
        RetainedConflict::ReadFailure => {
            let Err(value) = retained else {
                unreachable!("read failed")
            };
            binding_admission(value)
        }
    }
}
#[cfg(test)]
#[tokio::test]
async fn create_response_preserves_unavailable_sender_readback() {
    use super::{binding_tests, event_context_tests};
    use axum::body::to_bytes;
    use layer2_core::sandbox::binding::BindingConversationState;
    use tower::ServiceExt;
    let (app, _, _, principal) = binding_tests::fixture_for_owner_with_unavailable_context(
        BindingConversationState::Ready,
        "human",
    )
    .await;
    let mut body = serde_json::json!({
        "conversation": "conversation-external", "stream": true,
        "input": "Hello", "event_context": event_context_tests::context(),
    });
    let path = "/api/v2/responses";
    let first = app
        .clone()
        .oneshot(binding_tests::request(path, &principal, body.clone()))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    body["input"] = "Different".into();
    let refused = app
        .oneshot(binding_tests::request(path, &principal, body))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.headers()["retry-after"], "1");
    let bytes = to_bytes(refused.into_body(), 4096).await.unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["error"]["code"], "response_unavailable");
}

// formal: core — Expose only the selected missing, review or unavailable response. | replay_rules::read_disclosure
pub(super) fn read(error: AgentReadError) -> Response {
    tracing::debug!(error = %error, "Responses v2 history read refused");
    use crate::replay_rules::{read_disclosure, ReadDisclosure};
    match read_disclosure(super::read_cycle::read_fault(&error)) {
        ReadDisclosure::Missing => missing(),
        ReadDisclosure::Review => super::review::conflict(),
        ReadDisclosure::Unavailable => unavailable(),
    }
}

// formal: no decision — Attach the private read policy to the command refusal.
pub fn response_read_status_error(error: CommandAdmissionError) -> Response {
    private_read_error(admission(error))
}

// formal: no decision — Attach the private read policy to the Agent refusal.
pub fn response_read_authorization_error(error: AgentReadError) -> Response {
    private_read_error(read(error))
}

// formal: no decision — Set the fixed private no-store header.
fn private_read_error(mut response: Response) -> Response {
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response
}
// formal: no decision — Render the fixed admission aborted refusal.
pub(super) fn admission_aborted() -> Response {
    tracing::info!("Responses v2 command admission conclusively aborted");
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "agent_command_admission_aborted",
        "This admission attempt was rolled back. Check for a receipt, then retry the same request and idempotency key if needed.",
        None,
    )
}

// Closed categories only. The HTTP response deliberately conceals which
// credential, membership or resource lookup could not be completed.
// formal: core — Preserve the exact private reason, including the ledger's own code. | replay_rules::command_evidence
fn admission_reason(value: &CommandAdmissionError) -> &'static str {
    use CommandAdmissionError::{Access, Authority, Input, Ledger, ModelMismatch};
    use ResourceAccessError::{Membership, Store};
    let evidence = match value {
        Ledger(error) => CommandEvidence::Ledger(error.code()),
        Authority(CommandAuthorizationError::Unavailable) => CommandEvidence::Unavailable,
        Authority(CommandAuthorizationError::RenewalRequired) => CommandEvidence::Renewal,
        Authority(CommandAuthorizationError::Revoked) => CommandEvidence::Revoked,
        Access(Store(ResourceAccessStoreError::Conflict)) => CommandEvidence::StoreConflict,
        Access(Store(ResourceAccessStoreError::Corrupt)) => CommandEvidence::StoreCorrupt,
        Access(Store(ResourceAccessStoreError::Unavailable)) => CommandEvidence::StoreUnavailable,
        Access(Membership(MembershipError::Unavailable)) => CommandEvidence::MembershipUnavailable,
        Access(ResourceAccessError::Access(AccessError::RevalidationRequired)) => {
            CommandEvidence::Revalidation
        }
        Access(ResourceAccessError::AccountDeletionInProgress) => CommandEvidence::Deletion,
        Access(_) => CommandEvidence::Access,
        Input(_) => CommandEvidence::Input,
        ModelMismatch => CommandEvidence::Model,
    };
    command_evidence(evidence)
}

// formal: no decision — Project the original error variants and carry the budget, reset and funding values.
pub(super) fn command_fault(
    value: &CommandAdmissionError,
) -> CommandFault<layer2_core::budget::BudgetError, FundingError> {
    use AgentOperationError as I;
    use CommandAdmissionError::{Access, Authority, Input, Ledger, ModelMismatch};
    use CommandLedgerError as L;
    use ResourceAccessError::{Membership, Store};
    match value {
        Ledger(L::Budget(reason)) => CommandFault::Budget(*reason),
        Ledger(L::OwnerBudgetExhausted { reset_at }) => CommandFault::OwnerBudget(*reset_at),
        Ledger(L::AdmissionPaused) => CommandFault::LedgerPaused,
        Ledger(L::SessionCapacityUnavailable) => CommandFault::LedgerCapacity,
        Ledger(L::NotFound) => CommandFault::LedgerMissing,
        Ledger(L::Invalid) => CommandFault::LedgerInvalid,
        Ledger(L::IdempotencyConflict) => CommandFault::LedgerKey,
        Ledger(L::Conflict) => CommandFault::LedgerConflict,
        Ledger(L::KnownAborted) => CommandFault::LedgerAborted,
        Ledger(L::StaleClaim) => CommandFault::LedgerStale,
        Ledger(L::NotAdmissible) => CommandFault::LedgerRejected,
        Ledger(L::QueueFull) => CommandFault::LedgerFull,
        Ledger(_) => CommandFault::LedgerOther,
        Input(I::AdmissionPaused) => CommandFault::InputPaused,
        Input(I::SessionCapacityUnavailable) => CommandFault::InputCapacity,
        Input(I::ModelFundingUnsupported) => CommandFault::InputUnsupportedFunding,
        Input(I::ModelFunding(reason)) => CommandFault::InputFunding(*reason),
        Input(_) => CommandFault::InputOther,
        ModelMismatch => CommandFault::ModelMismatch,
        Authority(CommandAuthorizationError::RenewalRequired) => CommandFault::Renew,
        Authority(CommandAuthorizationError::Revoked) => CommandFault::Revoked,
        Authority(CommandAuthorizationError::Unavailable) => CommandFault::AuthorityUnavailable,
        Access(ResourceAccessError::Access(AccessError::NotFound)) => CommandFault::AccessMissing,
        Access(ResourceAccessError::Access(AccessError::Forbidden)) => {
            CommandFault::AccessForbidden
        }
        Access(ResourceAccessError::Access(AccessError::UnsafeInteractiveShare)) => {
            CommandFault::AccessUnsafeShare
        }
        Access(ResourceAccessError::Access(AccessError::RevalidationRequired)) => {
            CommandFault::AccessRevalidate
        }
        Access(Store(ResourceAccessStoreError::NotFound)) => CommandFault::StoreMissing,
        Access(Store(ResourceAccessStoreError::Conflict)) => CommandFault::StoreConflict,
        Access(Store(ResourceAccessStoreError::Corrupt)) => CommandFault::StoreCorrupt,
        Access(Store(ResourceAccessStoreError::Unavailable)) => CommandFault::StoreUnavailable,
        Access(Membership(MembershipError::NotMember)) => CommandFault::MembershipMissing,
        Access(Membership(MembershipError::Unavailable)) => CommandFault::MembershipUnavailable,
        Access(ResourceAccessError::AccountDeletionInProgress) => CommandFault::AccountDeletion,
        Access(_) => CommandFault::AccessOther,
    }
}

// formal: core — Apply the public refusal selected from the original command error. | replay_rules::command_problem
pub(super) fn admission(value: CommandAdmissionError) -> Response {
    tracing::info!(
        reason = admission_reason(&value),
        "Responses v2 command admission refused"
    );
    match command_problem(command_fault(&value)) {
        CommandProblem::Capacity => session_capacity(),
        CommandProblem::Paused => admission_paused(),
        CommandProblem::UnsupportedFunding => model_funding(FundingError::Unsupported),
        CommandProblem::Funding(reason) => model_funding(reason),
        CommandProblem::Model => field(
            "model",
            "model_mismatch",
            "model must match the current Agent conversation settings.",
        ),
        CommandProblem::Input => field(
            "input",
            "invalid_response_input",
            "The Agent accepts bounded text input; this input is invalid or unsupported.",
        ),
        CommandProblem::Renew => error(
            StatusCode::UNAUTHORIZED,
            "session_renewal_required",
            "Refresh your sign-in, then retry with the same idempotency key.",
            None,
        ),
        CommandProblem::Revoked => error(
            StatusCode::FORBIDDEN,
            "command_authority_required",
            "Current credential custody does not authorize durable command execution.",
            None,
        ),
        CommandProblem::Missing => missing(),
        CommandProblem::Forbidden => forbidden(),
        CommandProblem::InvalidKey => field(
            "Idempotency-Key",
            "invalid_idempotency_key",
            "Idempotency-Key must contain 1 to 256 bytes without control characters.",
        ),
        CommandProblem::Full => error(
            StatusCode::TOO_MANY_REQUESTS,
            "agent_command_queue_full",
            "The Agent command queue is full. Retry the same request after capacity is available.",
            None,
        ),
        // A final 402: the helper adds Retry-After only to 429 and 503.
        CommandProblem::Budget(reason) => error(
            StatusCode::PAYMENT_REQUIRED,
            reason.code(),
            reason.guidance(),
            None,
        ),
        CommandProblem::OwnerBudget(reset_at) => {
            error(
                StatusCode::PAYMENT_REQUIRED,
                layer2_core::budget::BudgetError::OwnerExhausted.code(),
                &crate::model_budget_problem::owner_reset_guidance(reset_at),
                None,
            )
        }
        CommandProblem::KeyConflict => error(
            StatusCode::CONFLICT,
            "agent_command_key_conflict",
            "This idempotency key already identifies different input.",
            Some("Idempotency-Key"),
        ),
        CommandProblem::Rejected => error(
            StatusCode::CONFLICT,
            "agent_command_not_admissible",
            "This request was not admitted. Its answer or Agent is no longer eligible.",
            None,
        ),
        CommandProblem::Conflict => error(
            StatusCode::CONFLICT,
            "agent_command_admission_conflict",
            "The Agent cannot admit the request from this observation. Check for a receipt using the same key.",
            None,
        ),
        CommandProblem::Unavailable => unavailable(),
    }
}

// formal: no decision — Render the fixed forbidden refusal.
fn forbidden() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "response_forbidden",
        "This resource does not permit the requested interaction.",
        None,
    )
}

// formal: core — Return a forbidden refusal or a final funding response without retry guidance. | replay_rules::funding_response
fn model_funding(reason: FundingError) -> Response {
    let fault = match reason {
        FundingError::Forbidden => FundingFault::Forbidden,
        FundingError::Unsupported => FundingFault::Unsupported,
        FundingError::Insufficient => FundingFault::Insufficient,
        FundingError::Unavailable => FundingFault::Unavailable,
        FundingError::Expired => FundingFault::Expired,
        FundingError::BindingChanged => FundingFault::BindingChanged,
        FundingError::NoReservation => FundingFault::NoReservation,
        FundingError::CheckpointChanged => FundingFault::CheckpointChanged,
        FundingError::ReconciliationRequired => FundingFault::ReconciliationRequired,
    };
    if funding_response(fault) == FundingResponse::Forbidden {
        return forbidden();
    }
    let (status, _, message, code) = crate::model_funding_problem::projection(reason);
    let mut response = error(status, code, message, None);
    // A funding outcome cannot authorize resending an uncertain original intent.
    response.headers_mut().remove("retry-after");
    response
}

// formal: core — Preserve the original command failure or route the owner handoff for this operation. | replay_rules::queue_response
pub(super) fn queued_refusal(
    operation: QueueOperation,
    value: layer2_core::sandbox::agent_io::QueuedCancellationError,
    rejected: fn() -> Response,
    admission: fn(CommandAdmissionError) -> Response,
) -> Response {
    use layer2_core::sandbox::agent_io::QueuedCancellationError;
    let fault = match value {
        QueuedCancellationError::Admission(value) => QueueFault::Admission(value),
        QueuedCancellationError::NotAdmitted => QueueFault::NotAdmitted,
        QueuedCancellationError::OwnerRequired => QueueFault::OwnerRequired,
    };
    match queue_response(operation, fault) {
        QueueResponse::Admission(value) => admission(value),
        QueueResponse::NotAdmitted => rejected(),
        QueueResponse::Unavailable => admission(CommandLedgerError::Unavailable.into()),
        QueueResponse::OwnerHandoff => {
            let mut response = error(
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_owner_unavailable",
                "The Agent owner is temporarily unavailable. Retry with the original cancellation key and body.",
                None,
            );
            response
                .extensions_mut()
                .insert(super::QueuedCancellationNeedsOwner);
            response
        }
    }
}

#[cfg(test)]
#[tokio::test]
async fn unavailable_admission_reasons_stay_distinct_and_private() {
    for (failure, reason) in [
        (
            CommandAuthorizationError::Unavailable.into(),
            "command_authority_unavailable",
        ),
        (
            CommandLedgerError::Unavailable.into(),
            "agent_command_ledger_unavailable",
        ),
        (
            ResourceAccessError::Store(ResourceAccessStoreError::Unavailable).into(),
            "resource_store_unavailable",
        ),
        (
            ResourceAccessError::Membership(MembershipError::Unavailable).into(),
            "membership_unavailable",
        ),
    ] {
        assert_eq!(admission_reason(&failure), reason);
        let response = admission(failure);
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"]["code"], "response_unavailable");
        assert!(!body.to_string().contains(reason));
    }
}

#[cfg(test)]
#[tokio::test]
async fn owner_budget_reset_preserves_the_responses_error_shape() {
    let reset_at = layer2_core::seconds_from_rfc3339("2026-12-01T00:00:00Z").unwrap();
    let response = admission(CommandLedgerError::OwnerBudgetExhausted { reset_at }.into());
    assert_eq!(response.status(), StatusCode::PAYMENT_REQUIRED);
    assert!(response.headers().get("retry-after").is_none());

    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let error = &body["error"];
    assert_eq!(error["code"], "owner_budget_exhausted");
    assert_eq!(error.as_object().unwrap().len(), 4);
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("2026-12-01T00:00:00Z"));
}

#[cfg(test)]
mod admission_pause_tests {
    use super::*;

    #[tokio::test]
    async fn response_admission_and_binding_admission_keep_operator_pause_typed() {
        for response in [
            admission(CommandAdmissionError::Ledger(
                CommandLedgerError::AdmissionPaused,
            )),
            binding_admission(CommandAdmissionError::Ledger(
                CommandLedgerError::AdmissionPaused,
            )),
        ] {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "60");
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["error"]["code"], "admission_paused");
            assert_eq!(
                body["error"]["message"],
                layer2_core::admission::ADMISSION_PAUSED_GUIDANCE
            );
        }
    }
}

#[cfg(test)]
mod session_capacity_tests {
    use super::*;

    #[tokio::test]
    async fn session_capacity_refusals_preserve_the_response_error_contract() {
        for response in [
            admission(CommandAdmissionError::Ledger(
                CommandLedgerError::SessionCapacityUnavailable,
            )),
            binding_admission(CommandAdmissionError::Input(
                layer2_core::sandbox::AgentOperationError::SessionCapacityUnavailable,
            )),
        ] {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "60");
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["error"]["code"], "session_capacity_unavailable");
            assert_eq!(
                body["error"]["message"],
                layer2_core::admission::CapacityKind::ActiveSessions.guidance()
            );
            assert!(!body.to_string().contains("limit"));
            assert!(!body.to_string().contains("count"));
        }
    }
}

#[cfg(test)]
#[tokio::test]
async fn responses_model_funding_contract() {
    crate::model_funding_problem_tests::assert_funding_contract(
        |value| admission(value.into()),
        true,
    )
    .await;
}

#[cfg(test)]
#[tokio::test]
async fn responses_invalid_input_remains_invalid() {
    crate::model_funding_problem_tests::assert_invalid_contract(
        |value| admission(value.into()),
        "invalid_response_input",
    )
    .await;
}

#[cfg(test)]
#[tokio::test]
async fn binding_model_funding_contract() {
    crate::model_funding_problem_tests::assert_funding_contract(
        |value| binding_admission(value.into()),
        true,
    )
    .await;
}

#[cfg(test)]
#[tokio::test]
async fn binding_invalid_input_remains_invalid() {
    crate::model_funding_problem_tests::assert_invalid_contract(
        |value| binding_admission(value.into()),
        "invalid_response_input",
    )
    .await;
}

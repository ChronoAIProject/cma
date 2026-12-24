//! Definitions that move to `cma-conversation-service`.

use super::*;

pub(in super::super) fn field(field: &str, code: &str, message: &str) -> Response {
    error(StatusCode::UNPROCESSABLE_ENTITY, code, message, Some(field))
}

pub fn missing() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "response_not_found",
        "The requested response or conversation is unavailable.",
        None,
    )
}

pub(in super::super) fn admission_paused() -> Response {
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

pub(in super::super) fn read(error: AgentReadError) -> Response {
    tracing::debug!(error = %error, "Responses v2 history read refused");
    match error {
        AgentReadError::NotFound => missing(),
        AgentReadError::CommandOutputMismatch => super::super::review::conflict(),
        _ => unavailable(),
    }
}

pub fn response_read_status_error(error: CommandAdmissionError) -> Response {
    private_read_error(admission(error))
}

pub fn response_read_authorization_error(error: AgentReadError) -> Response {
    private_read_error(read(error))
}

pub(super) fn private_read_error(mut response: Response) -> Response {
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

pub(in super::super) fn admission(value: CommandAdmissionError) -> Response {
    tracing::info!(
        reason = admission_reason(&value),
        "Responses v2 command admission refused"
    );
    match value {
        CommandAdmissionError::Ledger(CommandLedgerError::SessionCapacityUnavailable)
        | CommandAdmissionError::Input(
            layer2_core::sandbox::AgentOperationError::SessionCapacityUnavailable,
        ) => session_capacity(),
        CommandAdmissionError::Ledger(CommandLedgerError::AdmissionPaused)
        | CommandAdmissionError::Input(
            layer2_core::sandbox::AgentOperationError::AdmissionPaused,
        ) => admission_paused(),
        CommandAdmissionError::Input(
            layer2_core::sandbox::AgentOperationError::ModelFundingUnsupported,
        ) => model_funding(layer2_core::sandbox::model_credit::FundingError::Unsupported),
        CommandAdmissionError::Input(layer2_core::sandbox::AgentOperationError::ModelFunding(
            reason,
        )) => model_funding(reason),
        CommandAdmissionError::ModelMismatch => field(
            "model",
            "model_mismatch",
            "model must match the current Agent conversation settings.",
        ),
        CommandAdmissionError::Input(_) => field(
            "input",
            "invalid_response_input",
            "The Agent accepts bounded text input; this input is invalid or unsupported.",
        ),
        CommandAdmissionError::Authority(CommandAuthorizationError::RenewalRequired) => error(
            StatusCode::UNAUTHORIZED,
            "session_renewal_required",
            "Refresh your sign-in, then retry with the same idempotency key.",
            None,
        ),
        CommandAdmissionError::Authority(CommandAuthorizationError::Revoked) => error(
            StatusCode::FORBIDDEN,
            "command_authority_required",
            "Current credential custody does not authorize durable command execution.",
            None,
        ),
        CommandAdmissionError::Ledger(CommandLedgerError::NotFound)
        | CommandAdmissionError::Access(ResourceAccessError::Access(AccessError::NotFound))
        | CommandAdmissionError::Access(ResourceAccessError::Store(
            ResourceAccessStoreError::NotFound,
        ))
        | CommandAdmissionError::Access(ResourceAccessError::Membership(
            MembershipError::NotMember,
        )) => missing(),
        CommandAdmissionError::Access(ResourceAccessError::Access(
            AccessError::Forbidden | AccessError::UnsafeInteractiveShare,
        )) => forbidden(),
        CommandAdmissionError::Ledger(CommandLedgerError::Invalid) => field(
            "Idempotency-Key",
            "invalid_idempotency_key",
            "Idempotency-Key must contain 1 to 256 bytes without control characters.",
        ),
        CommandAdmissionError::Ledger(CommandLedgerError::QueueFull) => error(
            StatusCode::TOO_MANY_REQUESTS,
            "agent_command_queue_full",
            "The Agent command queue is full. Retry the same request after capacity is available.",
            None,
        ),
        // A final 402: the helper adds Retry-After only to 429 and 503.
        CommandAdmissionError::Ledger(CommandLedgerError::Budget(reason)) => error(
            StatusCode::PAYMENT_REQUIRED,
            reason.code(),
            reason.guidance(),
            None,
        ),
        CommandAdmissionError::Ledger(CommandLedgerError::OwnerBudgetExhausted { reset_at }) => {
            error(
                StatusCode::PAYMENT_REQUIRED,
                layer2_core::budget::BudgetError::OwnerExhausted.code(),
                &crate::model_budget_problem::owner_reset_guidance(reset_at),
                None,
            )
        }
        CommandAdmissionError::Ledger(CommandLedgerError::IdempotencyConflict) => error(
            StatusCode::CONFLICT,
            "agent_command_key_conflict",
            "This idempotency key already identifies different input.",
            Some("Idempotency-Key"),
        ),
        CommandAdmissionError::Ledger(CommandLedgerError::NotAdmissible) => error(
            StatusCode::CONFLICT,
            "agent_command_not_admissible",
            "This request was not admitted. Its answer or Agent is no longer eligible.",
            None,
        ),
        CommandAdmissionError::Ledger(
            CommandLedgerError::Conflict
            | CommandLedgerError::KnownAborted
            | CommandLedgerError::StaleClaim,
        ) => error(
            StatusCode::CONFLICT,
            "agent_command_admission_conflict",
            "The Agent cannot admit the request from this observation. Check for a receipt using the same key.",
            None,
        ),
        _ => unavailable(),
    }
}

pub(super) fn forbidden() -> Response {
    error(
        StatusCode::FORBIDDEN,
        "response_forbidden",
        "This resource does not permit the requested interaction.",
        None,
    )
}

pub(super) fn model_funding(reason: layer2_core::sandbox::model_credit::FundingError) -> Response {
    if reason == layer2_core::sandbox::model_credit::FundingError::Forbidden {
        return forbidden();
    }
    let (status, _, message, code) = crate::model_funding_problem::projection(reason);
    let mut response = error(status, code, message, None);
    // A funding outcome cannot authorize resending an uncertain original intent.
    response.headers_mut().remove("retry-after");
    response
}

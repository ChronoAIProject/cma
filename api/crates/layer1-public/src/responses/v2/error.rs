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
    AgentReadError,
};
use serde::Serialize;
use utoipa::ToSchema;

mod to_cma_auth;
pub(super) use to_cma_auth::error;
pub use to_cma_auth::unauthenticated;
pub(super) use to_cma_auth::unavailable;
pub(super) use to_cma_auth::ResponsesV2ErrorEnvelope;
mod to_cma_conversation_service;
pub(super) use to_cma_conversation_service::admission;
pub(super) use to_cma_conversation_service::admission_paused;
pub(super) use to_cma_conversation_service::field;
pub use to_cma_conversation_service::missing;
pub(super) use to_cma_conversation_service::read;
pub use to_cma_conversation_service::response_read_authorization_error;
pub use to_cma_conversation_service::response_read_status_error;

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

pub(super) fn binding_admission(value: CommandAdmissionError) -> Response {
    if matches!(
        value,
        CommandAdmissionError::Ledger(CommandLedgerError::IdempotencyConflict)
    ) {
        return message_key_reused();
    }
    if matches!(
        value,
        CommandAdmissionError::Ledger(CommandLedgerError::NotFound)
            | CommandAdmissionError::Access(ResourceAccessError::Access(AccessError::NotFound))
            | CommandAdmissionError::Access(ResourceAccessError::Store(
                ResourceAccessStoreError::NotFound
            ))
    ) {
        return error(
            StatusCode::GONE,
            "partition_agent_missing",
            "The binding conversation's Agent is missing. Inspect the binding conversation mapping before reconnecting the channel.",
            Some("conversation"),
        );
    }
    if matches!(
        value,
        CommandAdmissionError::Ledger(CommandLedgerError::NotAdmissible)
    ) {
        return error(
            StatusCode::CONFLICT,
            "partition_agent_unavailable",
            "The binding conversation's Agent cannot accept input. Inspect its lifecycle state before retrying.",
            Some("conversation"),
        );
    }
    // A concurrent Agent/lifecycle write invalidates the reservation snapshot.
    // Binding clients retry 429 with the same event and key under their bounded
    // provider retry policy; permanent input and admissibility refusals remain
    // distinct and must not be reclassified as capacity.
    if matches!(
        value,
        CommandAdmissionError::Ledger(
            CommandLedgerError::Conflict | CommandLedgerError::KnownAborted
        )
    ) {
        error(
            StatusCode::TOO_MANY_REQUESTS,
            "agent_command_admission_conflict",
            "The Agent changed while admitting this event. Retry the same request and idempotency key.",
            None,
        )
    } else {
        admission(value)
    }
}

pub(super) fn message_key_reused() -> Response {
    field(
        "Idempotency-Key",
        "agent_command_key_conflict",
        "This idempotency key already identifies different input.",
    )
}

pub(super) fn retained_message_conflict(
    retained: Result<Option<layer2_core::sandbox::agent_io::AgentCommand>, CommandAdmissionError>,
) -> Response {
    match retained {
        Ok(Some(_)) => message_key_reused(),
        Ok(None) => admission(CommandLedgerError::IdempotencyConflict.into()),
        Err(value) => binding_admission(value),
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
fn admission_reason(value: &CommandAdmissionError) -> &'static str {
    use CommandAdmissionError::{Access, Authority, Input, Ledger, ModelMismatch};
    use ResourceAccessError::{Membership, Store};
    match value {
        Ledger(error) => error.code(),
        Authority(CommandAuthorizationError::Unavailable) => "command_authority_unavailable",
        Authority(CommandAuthorizationError::RenewalRequired) => "session_renewal_required",
        Authority(CommandAuthorizationError::Revoked) => "command_authority_revoked",
        Access(Store(ResourceAccessStoreError::Conflict)) => "resource_snapshot_conflict",
        Access(Store(ResourceAccessStoreError::Corrupt)) => "resource_snapshot_corrupt",
        Access(Store(ResourceAccessStoreError::Unavailable)) => "resource_store_unavailable",
        Access(Membership(MembershipError::Unavailable)) => "membership_unavailable",
        Access(ResourceAccessError::Access(AccessError::RevalidationRequired)) => {
            "revalidation_required"
        }
        Access(ResourceAccessError::AccountDeletionInProgress) => "account_deletion_in_progress",
        Access(_) => "resource_access_refused",
        Input(_) => "input_refused",
        ModelMismatch => "model_mismatch",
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

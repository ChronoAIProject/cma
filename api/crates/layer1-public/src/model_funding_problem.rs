use std::time::SystemTime;

use axum::{
    http::{header, HeaderValue, StatusCode},
    response::Response,
};
use layer2_core::sandbox::agent_io::{FundingAdmissionRefusal, FundingRefusalReason};
use layer2_core::sandbox::model_credit::FundingError;
use serde::Serialize;
use serde_json::json;

/// Evidence scoped to this exact request. Its presence means admission was
/// definitively refused. The revision is an opaque identifier.
#[derive(Serialize, utoipa::ToSchema)]
pub(crate) struct FundingRefusalEvidence {
    version: u8,
    state: &'static str,
    attempt_revision: String,
    retry: &'static str,
}

pub(crate) fn projection(
    reason: FundingError,
) -> (StatusCode, &'static str, &'static str, &'static str) {
    match reason {
        FundingError::Unsupported => (
            StatusCode::SERVICE_UNAVAILABLE,
            "model-funding-unsupported",
            "Guaranteed model funding is not supported for this route. Keep the original request key and check its status before submitting again.",
            "model_funding_unsupported",
        ),
        FundingError::Insufficient => (
            StatusCode::PAYMENT_REQUIRED,
            "model-funding-insufficient",
            "Model funding is insufficient for this turn. Contact the person who manages model funding. Keep the original request key and check its status before submitting again.",
            "model_funding_insufficient",
        ),
        FundingError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "model-funding-unavailable",
            "Model funding could not be verified. Check the original request status with the same key; do not submit a replacement request.",
            "model_funding_unavailable",
        ),
        FundingError::Expired => (
            StatusCode::CONFLICT,
            "model-funding-expired",
            "The model funding reservation has expired. Check the original request status before requesting funding again.",
            "model_funding_expired",
        ),
        FundingError::BindingChanged => (
            StatusCode::CONFLICT,
            "model-funding-binding-changed",
            "Model funding no longer matches the current selection. Check the original request status and review the selection before requesting funding again.",
            "model_funding_binding_changed",
        ),
        FundingError::CheckpointChanged => (
            StatusCode::CONFLICT,
            "model-funding-checkpoint-conflict",
            "The model funding checkpoint changed. Read the original request status before taking further action.",
            "model_funding_checkpoint_conflict",
        ),
        // Absence alone proves neither admission refusal nor settlement finality.
        FundingError::NoReservation | FundingError::ReconciliationRequired => (
            StatusCode::SERVICE_UNAVAILABLE,
            "model-funding-reconciliation-required",
            "The original model request requires reconciliation. Check its status with the same key; do not submit a replacement request.",
            "model_funding_reconciliation_required",
        ),
        FundingError::Forbidden => (
            StatusCode::FORBIDDEN,
            "sandbox-use-forbidden",
            "This operation requires authority to use the caller's sandboxes.",
            "forbidden",
        ),
    }
}

pub(crate) fn refusal_fields(
    refusal: &FundingAdmissionRefusal,
) -> (
    StatusCode,
    &'static str,
    &'static str,
    &'static str,
    FundingRefusalEvidence,
) {
    let (status, slug, _, code) = projection(refusal.reason().into());
    let (detail, retry) = match refusal.reason() {
        FundingRefusalReason::Unavailable => (
            "Funding authorization is temporarily unavailable. Work did not start. Retry the original request after the indicated delay.",
            "same_request",
        ),
        FundingRefusalReason::Insufficient => (
            "There are not enough model credits to start this task. Ask the person who manages model funding to add credits, then retry the original request.",
            "after_funding_change",
        ),
        FundingRefusalReason::Unsupported => (
            "Funding authorization is not supported for this model route. Work did not start.",
            "unsupported",
        ),
    };
    let evidence = FundingRefusalEvidence {
        version: 1,
        state: "refused",
        attempt_revision: refusal.attempt_revision().to_string(),
        retry,
    };
    (status, slug, detail, code, evidence)
}

pub(crate) fn apply_retry_after(response: &mut Response, refusal: &FundingAdmissionRefusal) {
    if let Some(seconds) = refusal.retry_after_seconds(SystemTime::now()) {
        response.headers_mut().insert(
            header::RETRY_AFTER,
            HeaderValue::from_str(&seconds.to_string()).expect("integer Retry-After"),
        );
    }
}

pub(crate) fn rest_refusal(refusal: FundingAdmissionRefusal) -> Response {
    let (status, slug, detail, code, evidence) = refusal_fields(&refusal);
    let mut body = crate::rest::problem_document(status, slug, detail, code);
    body["admission"] = json!(evidence);
    let mut response = crate::rest::problem_response(status, body);
    apply_retry_after(&mut response, &refusal);
    response
}

use axum::{http::StatusCode, response::Response};
use layer2_core::budget::BudgetError;
use std::time::{Duration, UNIX_EPOCH};

mod to_cma_conversation_service;
pub(crate) use to_cma_conversation_service::owner_reset_guidance;

pub(crate) fn owner_exhausted(reset_at: u64) -> Response {
    let status = StatusCode::PAYMENT_REQUIRED;
    let body = crate::rest::problem_document(
        status,
        "model-budget-refused",
        &owner_reset_guidance(reset_at),
        BudgetError::OwnerExhausted.code(),
    );
    crate::rest::problem_response(status, body)
}

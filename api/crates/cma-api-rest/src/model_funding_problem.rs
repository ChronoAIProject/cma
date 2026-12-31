use crate::refusal_rules::{funding_refusal, FundingRefusal};
use axum::http::StatusCode;
use layer2_core::sandbox::model_credit::FundingError;

// formal: core — Project the exact funding refusal tag and convert its proved status to the HTTP type. | refusal_rules::funding_refusal
pub fn projection(reason: FundingError) -> (StatusCode, &'static str, &'static str, &'static str) {
    let reason = match reason {
        FundingError::Unsupported => FundingRefusal::Unsupported,
        FundingError::Insufficient => FundingRefusal::Insufficient,
        FundingError::Unavailable => FundingRefusal::Unavailable,
        FundingError::Expired => FundingRefusal::Expired,
        FundingError::BindingChanged => FundingRefusal::BindingChanged,
        FundingError::CheckpointChanged => FundingRefusal::CheckpointChanged,
        FundingError::NoReservation => FundingRefusal::NoReservation,
        FundingError::ReconciliationRequired => FundingRefusal::ReconciliationRequired,
        FundingError::Forbidden => FundingRefusal::Forbidden,
    };
    let (status, slug, detail, code) = funding_refusal(reason);
    (
        StatusCode::from_u16(status).expect("reviewed model funding status"),
        slug,
        detail,
        code,
    )
}

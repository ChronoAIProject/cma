//! Closed vocabulary for external execution and delivery evidence.

#[derive(Clone, Copy)]
pub enum Stage {
    ProviderStart,
    Delivery,
}

pub struct Scope<'a> {
    pub stage: Stage,
    pub operation: &'a str,
    pub target: &'a str,
    pub admitted_at: i64,
}

#[derive(Clone, Copy)]
pub enum AttemptResult {
    Recovered,
    StillUnknown,
    Unavailable,
    Refused,
    Rejected,
    RetryRequired,
}

#[derive(Clone, Copy)]
pub enum Attempt {
    ReadReceipt(AttemptResult),
    RetryOriginalRequest(AttemptResult),
}

#[derive(Clone, Copy)]
pub enum Observation {
    WriteUnconfirmed,
    ReadingReceipt,
    StorageUnavailable,
    ReplayingRequest,
    Accepted,
    Confirmed,
    Rejected,
    Partial,
    ReceiptMissing,
    ReceiptUnconfirmed,
    NoIdempotency,
    ProviderUncertain,
    ProviderRetryRequired,
    RecoveryStorageUnavailable,
    RecoveryAuthorityLost,
    RecoveryRefused,
}

impl Observation {
    pub fn fields(
        self,
    ) -> (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static str,
    ) {
        // Availability, outcome, recovery action, reason and durable proof.
        match self {
            Self::WriteUnconfirmed => (
                "waiting_storage",
                "reconciling",
                "inspect_only",
                "receipt_write_unconfirmed",
                "none",
            ),
            Self::ReadingReceipt => (
                "current",
                "reconciling",
                "read_receipt",
                "retained_intent",
                "none",
            ),
            Self::StorageUnavailable => (
                "waiting_storage",
                "reconciling",
                "read_receipt",
                "storage_unavailable",
                "none",
            ),
            Self::ReplayingRequest => (
                "current",
                "reconciling",
                "retry_original_request",
                "exact_body_idempotency",
                "none",
            ),
            Self::Accepted => (
                "current",
                "accepted_pending",
                "replay_response",
                "receipt_recovered",
                "retained_receipt",
            ),
            Self::Confirmed => (
                "current",
                "confirmed",
                "none",
                "receipt_recovered",
                "retained_receipt",
            ),
            Self::Rejected => (
                "current",
                "rejected",
                "none",
                "receipt_recovered",
                "retained_receipt",
            ),
            Self::Partial => (
                "current",
                "partial",
                "await_operator",
                "partial_receipt",
                "retained_receipt",
            ),
            Self::ReceiptMissing => (
                "current",
                "manual_required",
                "await_operator",
                "receipt_missing",
                "none",
            ),
            Self::ReceiptUnconfirmed => (
                "current",
                "manual_required",
                "await_operator",
                "receipt_unconfirmed",
                "none",
            ),
            Self::NoIdempotency => (
                "current",
                "manual_required",
                "await_operator",
                "no_idempotency",
                "none",
            ),
            Self::ProviderUncertain => (
                "current",
                "reconciling",
                "inspect_only",
                "provider_receipt_unconfirmed",
                "none",
            ),
            Self::ProviderRetryRequired => (
                "current",
                "retry_pending",
                "retry_original_request",
                "provider_not_accepted",
                "none",
            ),
            Self::RecoveryStorageUnavailable => (
                "waiting_storage",
                "reconciling",
                "inspect_only",
                "storage_unavailable",
                "none",
            ),
            Self::RecoveryAuthorityLost => (
                "current",
                "reconciling",
                "inspect_only",
                "recovery_authority_lost",
                "none",
            ),
            Self::RecoveryRefused => (
                "current",
                "manual_required",
                "await_operator",
                "recovery_refused",
                "none",
            ),
        }
    }
}

pub const ATTEMPTS: &str = "cmaeg_outcome_reconciliation_attempts_total";
pub const LAST_SUCCESS: &str =
    "cmaeg_replica_uncertainty_observation_last_success_timestamp_seconds";

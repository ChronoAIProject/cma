//! Bounded observations of durable execution and delivery evidence.
use crate::replicas::diagnostics::LogLimit;
use sha2::{Digest, Sha256};
use std::sync::Mutex;

#[derive(Clone, Copy)]
pub(crate) enum Stage {
    ProviderStart,
    Delivery,
}

pub(crate) struct Scope<'a> {
    pub(crate) stage: Stage,
    pub(crate) operation: &'a str,
    pub(crate) target: &'a str,
    pub(crate) admitted_at: i64,
}

#[derive(Clone, Copy)]
pub(crate) enum AttemptResult {
    Recovered,
    StillUnknown,
    Unavailable,
    Refused,
    Rejected,
    RetryRequired,
}

#[derive(Clone, Copy)]
pub(crate) enum Attempt {
    ReadReceipt(AttemptResult),
    RetryOriginalRequest(AttemptResult),
}

#[derive(Clone, Copy)]
pub(crate) enum Observation {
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
    fn fields(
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

#[derive(Default)]
pub(crate) struct Observer(Mutex<LogLimit>);

impl Observer {
    pub(crate) fn record(
        &self,
        scope: &Scope<'_>,
        observed_at: i64,
        observation: Observation,
        attempt: Option<Attempt>,
    ) {
        let stage = match scope.stage {
            Stage::ProviderStart => "provider_start",
            Stage::Delivery => "delivery",
        };
        if let Some(attempt) = attempt {
            let (action, result) = match attempt {
                Attempt::ReadReceipt(result) => ("read_receipt", result),
                Attempt::RetryOriginalRequest(result) => ("retry_original_request", result),
            };
            let result = match result {
                AttemptResult::Recovered => "recovered",
                AttemptResult::StillUnknown => "still_unknown",
                AttemptResult::Unavailable => "unavailable",
                AttemptResult::Refused => "refused",
                AttemptResult::Rejected => "rejected",
                AttemptResult::RetryRequired => "retry_required",
            };
            metrics::counter!(ATTEMPTS, "stage" => stage, "action" => action, "result" => result)
                .increment(1);
        }
        let (availability, outcome, action, reason, proof) = observation.fields();
        let operation_hash = hash(scope.operation);
        let key = format!("{stage}/{operation_hash}/{reason}/{outcome}");
        if !self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .allow_bounded(key)
        {
            return;
        }
        let target_hash = hash(scope.target);
        let operation_age_seconds = observed_at.saturating_sub(scope.admitted_at).max(0);
        let record_confirmation = if proof == "retained_receipt" {
            "confirmed"
        } else {
            "unconfirmed"
        };
        macro_rules! report {
            ($level:ident) => {
                tracing::$level!(
                    name: "external_outcome_observation",
                    parent: None,
                    stage, operation_hash, target_hash, availability, outcome, action, reason, proof,
                    observed_at, operation_age_seconds, record_confirmation,
                    "Observed external operation outcome"
                )
            };
        }
        match observation {
            Observation::RecoveryRefused => report!(error),
            Observation::WriteUnconfirmed
            | Observation::StorageUnavailable
            | Observation::Partial
            | Observation::ReceiptMissing
            | Observation::ReceiptUnconfirmed
            | Observation::NoIdempotency
            | Observation::ProviderUncertain
            | Observation::RecoveryStorageUnavailable
            | Observation::RecoveryAuthorityLost => report!(warn),
            _ => report!(info),
        }
    }
}

pub(crate) const ATTEMPTS: &str = "cmaeg_outcome_reconciliation_attempts_total";
pub(crate) const LAST_SUCCESS: &str =
    "cmaeg_replica_uncertainty_observation_last_success_timestamp_seconds";

fn hash(operation: &str) -> String {
    format!("{:x}", Sha256::digest(operation.as_bytes()))
}

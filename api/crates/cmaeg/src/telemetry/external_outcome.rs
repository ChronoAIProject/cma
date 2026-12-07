//! Bounded observations of durable execution and delivery evidence.
use crate::replicas::diagnostics::LogLimit;
use sha2::{Digest, Sha256};
use std::sync::Mutex;

pub(crate) use cmaeg_execution::telemetry::external_outcome::{
    Attempt, AttemptResult, Observation, Scope, Stage, ATTEMPTS, LAST_SUCCESS,
};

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

fn hash(operation: &str) -> String {
    format!("{:x}", Sha256::digest(operation.as_bytes()))
}

//! Store-specific outcomes without exposing identities or error text.
use layer2_core::sandbox::store::{SandboxRuntimeLossOutcome, SandboxStoreError};
use layer3_adapter::binding_diagnostics::Outcome;

// formal: core — Project legacy result variants into the closed store outcome and convert its tag | retry_rules::store_outcome
pub fn store_outcome<T>(result: &Result<T, SandboxStoreError>) -> Outcome {
    use crate::retry_rules::DiagnosticOutcome;
    match crate::retry_rules::store_outcome(
        result.is_ok(),
        matches!(result, Err(SandboxStoreError::Unavailable(_))),
        matches!(result, Err(SandboxStoreError::Corrupt(_))),
        matches!(result, Err(SandboxStoreError::Conflict)),
    ) {
        DiagnosticOutcome::Complete => Outcome::Complete,
        DiagnosticOutcome::Unavailable => Outcome::Unavailable,
        DiagnosticOutcome::Corrupt => Outcome::Corrupt,
        DiagnosticOutcome::Conflict => Outcome::Conflict,
        DiagnosticOutcome::Refused => Outcome::Refused,
    }
}

// formal: blocked — Legacy runtime loss outcome tags to closed diagnostic outcome | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn loss_outcome(result: &Result<SandboxRuntimeLossOutcome, SandboxStoreError>) -> Outcome {
    match result {
        Ok(SandboxRuntimeLossOutcome::RecoveryScheduled) => Outcome::RecoveryScheduled,
        Ok(SandboxRuntimeLossOutcome::Failed) => Outcome::Failed,
        Ok(SandboxRuntimeLossOutcome::Superseded) => Outcome::Superseded,
        Ok(SandboxRuntimeLossOutcome::NotEligible) => Outcome::NotEligible,
        Err(_) => store_outcome(result),
    }
}

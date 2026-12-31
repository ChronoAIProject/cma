//! One identity-bearing outcome even when the binding deadline drops recovery.
use layer2_core::{
    sandbox::store::{SandboxRuntimeLossOutcome, SandboxStoreError},
    SandboxId,
};

pub struct LossObservation<'a> {
    sandbox: &'a SandboxId,
    started: std::time::Instant,
    outcome: &'static str,
}
impl<'a> LossObservation<'a> {
    // formal: blocked — Capture loss target and Instant with fixed cancellation diagnostic | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    pub fn new(sandbox: &'a SandboxId) -> Self {
        Self {
            sandbox,
            started: std::time::Instant::now(),
            outcome: "cancelled",
        }
    }
    // formal: core — Convert legacy outcome to the neutral loss kind and store its proved closed label | retry_rules::loss_label
    pub fn finish(&mut self, result: &Result<SandboxRuntimeLossOutcome, SandboxStoreError>) {
        use crate::retry_rules::LossKind;
        self.outcome = crate::retry_rules::loss_label(match result {
            Ok(outcome) => loss_kind(*outcome),
            Err(_) => LossKind::Error,
        });
    }
}
impl Drop for LossObservation<'_> {
    // formal: blocked — Read the elapsed clock and emit one outcome using the exact telemetry_millis narrowing. | reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    fn drop(&mut self) {
        tracing::info!(target: "cma::sandbox::reconciliation::loss_observation", sandbox_id = %self.sandbox, outcome = self.outcome,
            elapsed_ms = crate::reconciliation_telemetry_rules::telemetry_millis(self.started.elapsed().as_nanos()),
            "runtime loss reconciliation outcome");
    }
}

// formal: no decision — Carry each store outcome into the identically named proof variant.
pub(crate) fn loss_kind(outcome: SandboxRuntimeLossOutcome) -> crate::retry_rules::LossKind {
    use crate::retry_rules::LossKind;
    match outcome {
        SandboxRuntimeLossOutcome::RecoveryScheduled => LossKind::RecoveryScheduled,
        SandboxRuntimeLossOutcome::Failed => LossKind::Failed,
        SandboxRuntimeLossOutcome::Superseded => LossKind::Superseded,
        SandboxRuntimeLossOutcome::NotEligible => LossKind::NotEligible,
    }
}

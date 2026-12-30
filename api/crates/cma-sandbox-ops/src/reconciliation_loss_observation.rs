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
    // formal: blocked — Legacy store outcome selects a closed loss result label | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    pub fn finish(&mut self, result: &Result<SandboxRuntimeLossOutcome, SandboxStoreError>) {
        self.outcome = match result {
            Ok(SandboxRuntimeLossOutcome::RecoveryScheduled) => "recovery_scheduled",
            Ok(SandboxRuntimeLossOutcome::Failed) => "failed",
            Ok(SandboxRuntimeLossOutcome::Superseded) => "superseded",
            Ok(SandboxRuntimeLossOutcome::NotEligible) => "not_eligible",
            Err(_) => "error",
        };
    }
}
impl Drop for LossObservation<'_> {
    // formal: blocked — Emit one elapsed loss observation on Drop | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
    fn drop(&mut self) {
        tracing::info!(target: "cma::sandbox::reconciliation::loss_observation", sandbox_id = %self.sandbox, outcome = self.outcome,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "runtime loss reconciliation outcome");
    }
}

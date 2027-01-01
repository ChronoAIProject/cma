use super::{
    super::replay_rules::{logs_phase, observation_hash},
    command_access_error_kind, CommandAdmissionError, CommandAuthorizationError,
    CommandLedgerError,
};
use layer2_core::diagnostic_context::DiagnosticContext;
use std::{future::Future, sync::Arc};
use tokio::time::Instant;

tokio::task_local! { static OBSERVATION: ExternalContextObservation; }

/// Opt-in, operation-scoped observation. A hash never grants read authority.
#[derive(Clone)]
pub struct ExternalContextObservation(Arc<str>);

impl ExternalContextObservation {
    // formal: core — Accept a correlation value for the log. | In-memory text | Keep the accepted value unchanged. | agent_command_service::replay_rules::observation_hash
    pub fn from_hash(hash: Arc<str>) -> Option<Self> {
        observation_hash(hash.as_bytes()).then_some(Self(hash))
    }

    // formal: no decision — Return the observation of this task.
    pub fn current() -> Option<Self> {
        OBSERVATION.try_with(Clone::clone).ok()
    }

    // formal: no decision — Return the correlation value.
    pub fn hash(&self) -> &str {
        &self.0
    }

    // formal: no decision — Run the work with this observation and its value in the log context.
    pub async fn scope<F: Future>(self, work: F) -> F::Output {
        let mut context = DiagnosticContext::current();
        context.request_hash = self.0.clone();
        context.scope(OBSERVATION.scope(self, work)).await
    }
}

struct BaselinePhase {
    phase: &'static str,
    started: std::time::Instant,
    completed: bool,
}
impl Drop for BaselinePhase {
    // formal: core — Log one phase without a correlation value. | Diagnostic event | Measure the elapsed time at the drop. | agent_command_service::replay_rules::logs_phase
    fn drop(&mut self) {
        if logs_phase(self.completed, self.phase) {
            let span = tracing::info_span!(target: "cma::responses::event_context", parent: None, "retained_context_diagnostic");
            let _entered = span.enter();
            tracing::info!(
                target: "cma::responses::event_context", parent: None,
                phase = self.phase,
                elapsed_ms = self.started.elapsed().as_millis() as u64,
                "retained event context phase"
            );
        }
    }
}

struct Phase {
    phase: &'static str,
    hash: Arc<str>,
    started: Instant,
    outcome: &'static str,
    reason: &'static str,
}

impl Phase {
    // formal: no decision — Log the phase with the given outcome and reason.
    fn log(&self, outcome: &'static str, reason: &'static str) {
        // JSON formatters may inspect the current span even for root events.
        // Enter an empty root only while emitting; never across an await.
        let span = tracing::info_span!(target: "cma::responses::event_context", parent: None, "retained_context_diagnostic");
        let _entered = span.enter();
        tracing::info!(
            target: "cma::responses::event_context",
            parent: None,
            attempt_hash = self.hash.as_ref(),
            phase = self.phase,
            outcome,
            reason,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "retained event context phase"
        );
    }
}

impl Drop for Phase {
    // formal: no decision — Log the last outcome of the phase.
    fn drop(&mut self) {
        self.log(self.outcome, self.reason);
    }
}

// formal: no decision — Run the work and log its phase. The answer is returned unchanged.
pub(super) async fn observe<T>(
    phase: &'static str,
    work: impl Future<Output = Result<T, CommandAdmissionError>>,
) -> Result<T, CommandAdmissionError> {
    let Some(observation) = ExternalContextObservation::current() else {
        // The default path retains completion-only phase records and total-on-drop.
        let mut timing = BaselinePhase {
            phase,
            started: std::time::Instant::now(),
            completed: false,
        };
        let result = work.await;
        timing.completed = true;
        return result;
    };
    let mut context = DiagnosticContext::current().with_phase(phase);
    context.request_hash = observation.0.clone();
    let mut timing = Phase {
        phase,
        hash: observation.0,
        started: Instant::now(),
        outcome: "cancelled",
        reason: "future_dropped",
    };
    timing.log("started", "none");
    let result = context.scope(work).await;
    (timing.outcome, timing.reason) = match &result {
        Ok(_) => ("completed", "none"),
        Err(error) => ("error", failure_reason(error)),
    };
    result
}

// formal: blocked — Name the reason of a failed read for its log entry. | Errors of their owners | Only an absent command and an unavailable store or authority have their own names. | diagnostics::tests::every_failure_has_its_reason
fn failure_reason(error: &CommandAdmissionError) -> &'static str {
    match error {
        CommandAdmissionError::Ledger(CommandLedgerError::NotFound) => "not_found",
        CommandAdmissionError::Ledger(CommandLedgerError::Unavailable) => "store_unavailable",
        CommandAdmissionError::Ledger(_) => "ledger_refusal",
        CommandAdmissionError::Access(error) => command_access_error_kind(error),
        CommandAdmissionError::Authority(CommandAuthorizationError::Unavailable) => {
            "authority_unavailable"
        }
        CommandAdmissionError::Authority(_) => "authority_refusal",
        CommandAdmissionError::Input(_) => "invalid_input",
        CommandAdmissionError::ModelMismatch => "model_mismatch",
    }
}

#[cfg(test)]
#[path = "external_event_read_diagnostics_tests.rs"]
mod tests;

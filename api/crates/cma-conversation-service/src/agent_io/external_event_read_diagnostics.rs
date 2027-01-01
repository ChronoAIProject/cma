use super::{CommandAdmissionError, CommandLedgerError};
use crate::external_event_diagnostic_policy::{
    EventDiagnostic, event_diagnostic_completion, event_phase_emitted, event_phase_reason,
};
use layer2_core::diagnostic_context::DiagnosticContext;
use std::{future::Future, sync::Arc};
use tokio::time::Instant;

tokio::task_local! { static OBSERVATION: ExternalContextObservation; }

/// Opt-in, operation-scoped observation. A hash never grants read authority.
#[derive(Clone)]
pub struct ExternalContextObservation(Arc<str>);

impl ExternalContextObservation {
    // formal: core — Admit only the exact lowercase hexadecimal diagnostic digest. | cma_types::resource_access::digest_valid
    pub fn from_hash(hash: Arc<str>) -> Option<Self> {
        cma_types::resource_access::digest_valid(&hash).then_some(Self(hash))
    }

    // formal: no decision — Borrow the active task observation, if installed.
    pub fn current() -> Option<Self> {
        OBSERVATION.try_with(Clone::clone).ok()
    }

    // formal: no decision — Borrow the exact retained hash.
    pub fn hash(&self) -> &str {
        &self.0
    }

    // formal: no decision — Install the supplied observation and its exact hash for the original future.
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
    // formal: core — Emit only the checked completed or total phase. | crate::external_event_diagnostic_policy::event_phase_emitted
    fn drop(&mut self) {
        if event_phase_emitted(self.phase, self.completed) {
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
    // formal: core — Emit the scoped diagnostic with the checked reason. | crate::external_event_diagnostic_policy::event_phase_reason
    fn log(&self, outcome: &'static str) {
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
            reason = event_phase_reason(outcome, self.reason),
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "retained event context phase"
        );
    }
}

impl Drop for Phase {
    // formal: no decision — Log the original recorded outcome when dropped.
    fn drop(&mut self) {
        self.log(self.outcome);
    }
}

// formal: core — Apply the checked completion labels to the original typed observation. | crate::external_event_diagnostic_policy::event_diagnostic_completion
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
    timing.log("started");
    let result = context.scope(work).await;
    let diagnostic = match &result {
        Ok(_) => EventDiagnostic::Complete,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::NotFound)) => EventDiagnostic::NotFound,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::Unavailable)) => EventDiagnostic::StoreUnavailable,
        Err(CommandAdmissionError::Ledger(_)) => EventDiagnostic::LedgerRefused,
        Err(CommandAdmissionError::Access(error)) => EventDiagnostic::Access(
            layer2_core::sandbox::agent_io::command_access_error_kind(error),
        ),
        Err(CommandAdmissionError::Authority(
            layer2_core::sandbox::agent_io::CommandAuthorizationError::Unavailable,
        )) => EventDiagnostic::AuthorityUnavailable,
        Err(CommandAdmissionError::Authority(_)) => EventDiagnostic::AuthorityRefused,
        Err(CommandAdmissionError::Input(_)) => EventDiagnostic::InvalidInput,
        Err(CommandAdmissionError::ModelMismatch) => EventDiagnostic::ModelMismatch,
    };
    (timing.outcome, timing.reason) = event_diagnostic_completion(diagnostic);
    result
}

#[cfg(test)]
#[path = "external_event_read_diagnostics_tests.rs"]
mod tests;

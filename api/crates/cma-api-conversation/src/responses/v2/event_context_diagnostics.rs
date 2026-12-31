use crate::replay_rules::{context_reason, context_setup, context_status, ContextSetup};
use axum::http::StatusCode;
use layer2_core::{
    diagnostic_context::DiagnosticContext, sandbox::agent_io::ExternalContextObservation,
};
use tokio::time::Instant;

pub(in crate::responses::v2) struct Phase(Option<ActivePhase>);

struct ActivePhase {
    phase: &'static str,
    hash: std::sync::Arc<str>,
    started: Instant,
    outcome: &'static str,
    reason: &'static str,
    status: Option<u16>,
}

impl Phase {
    // formal: no decision — Start the optional observer with the original attempt identity.
    pub fn new(phase: &'static str) -> Self {
        Self(ExternalContextObservation::current().map(|observation| {
            let value = ActivePhase {
                phase,
                hash: observation.hash().into(),
                started: Instant::now(),
                outcome: "cancelled",
                reason: "future_dropped",
                status: None,
            };
            value.log("started");
            value
        }))
    }

    // formal: core — Preserve the exact public status category for the observed read. | replay_rules::context_status
    pub fn response(&mut self, status: StatusCode) {
        let Some(active) = &mut self.0 else {
            return;
        };
        active.status = Some(status.as_u16());
        (active.outcome, active.reason) = context_status(status.as_u16());
    }
}

impl ActivePhase {
    // formal: core — Redact the reason for a starting phase. | replay_rules::context_reason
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
            reason = context_reason(outcome, self.reason),
            status = self.status,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "retained event context phase"
        );
    }
}

impl Drop for ActivePhase {
    // formal: no decision — Emit the recorded phase without changing it.
    fn drop(&mut self) {
        self.log(self.outcome);
    }
}

// formal: core — Preserve a completed missing lookup, authority refusal or dependency failure. | replay_rules::context_setup
pub(in crate::responses::v2) async fn setup<T>(
    work: impl std::future::Future<Output = Result<Option<T>, layer2_core::bots::BotError>>,
) -> Result<Option<T>, layer2_core::bots::BotError> {
    let Some(observation) = ExternalContextObservation::current() else {
        return work.await;
    };
    let mut timing = Phase::new("setup_context");
    let mut context = DiagnosticContext::current().with_phase("setup_context");
    context.request_hash = observation.hash().into();
    let result = context.scope(work).await;
    if let Some(active) = &mut timing.0 {
        let setup = match &result {
            Ok(Some(value)) => ContextSetup::Found(value),
            Ok(None) => ContextSetup::Absent,
            Err(layer2_core::bots::BotError::Forbidden) => ContextSetup::Forbidden,
            Err(_) => ContextSetup::Failed,
        };
        (active.outcome, active.reason) = context_setup(setup);
    }
    result
}

//! Scalar timings keep connection setup and independent renewal costs distinct.
use layer3_adapter::{
    desktop_ownership::{diagnostics, DesktopOpenError},
    AdapterError,
};
use std::{
    future::Future,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::Instant;

pub(super) async fn observe<T, E>(
    phase: &'static str,
    operation: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let mut timer = Timer::new(phase);
    let result = operation.await;
    timer.outcome = if result.is_ok() { "success" } else { "failure" };
    result
}

pub(super) async fn observe_receiver_challenge<T>(
    operation: impl Future<Output = layer3_adapter::Result<T>>,
) -> Result<T, super::DesktopError> {
    let mut timer = Timer::new("receiver_challenge");
    let attempt_id = uuid::Uuid::new_v4();
    timer.attempt_id = Some(attempt_id);
    timer.request_hash = Some(crate::diagnostic_context::DiagnosticContext::current().request_hash);
    timer.failure_reason = Some("cancelled");
    match tokio::time::timeout(
        Duration::from_secs(3),
        diagnostics::scope_receiver_challenge(attempt_id, operation),
    )
    .await
    {
        Ok(Ok(value)) => {
            timer.outcome = "success";
            timer.failure_reason = None;
            Ok(value)
        }
        Ok(Err(error)) => {
            timer.outcome = "failure";
            timer.failure_reason = Some(diagnostics::adapter_reason(&error));
            Err(super::DesktopError::adapter(error))
        }
        Err(_) => {
            timer.outcome = "failure";
            timer.failure_reason = Some("deadline");
            Err(super::DesktopError::RuntimeUnavailable)
        }
    }
}

pub(super) async fn observe_runtime_open<T>(
    deadline: Instant,
    operation: impl Future<Output = Result<T, DesktopOpenError>>,
) -> Result<T, DesktopOpenError> {
    let mut timer = Timer::new("runtime_open");
    let attempt_id = uuid::Uuid::new_v4();
    timer.attempt_id = Some(attempt_id);
    timer.request_hash = Some(crate::diagnostic_context::DiagnosticContext::current().request_hash);
    timer.failure_reason = Some("cancelled");
    match tokio::time::timeout_at(deadline, diagnostics::scope(attempt_id, operation)).await {
        Ok(Ok(value)) => {
            timer.outcome = "success";
            timer.failure_reason = None;
            Ok(value)
        }
        Ok(Err(failure)) => {
            timer.outcome = "failure";
            timer.failure_reason = Some(diagnostics::adapter_reason(&failure.error));
            Err(failure)
        }
        Err(_) => {
            timer.outcome = "failure";
            timer.failure_reason = Some("deadline");
            Err(DesktopOpenError::uncertain(AdapterError::Unavailable(
                "desktop open deadline elapsed".into(),
            )))
        }
    }
}

struct Timer {
    phase: &'static str,
    started: Option<Instant>,
    outcome: &'static str,
    attempt_id: Option<uuid::Uuid>,
    request_hash: Option<std::sync::Arc<str>>,
    failure_reason: Option<&'static str>,
}

impl Timer {
    fn new(phase: &'static str) -> Self {
        Self {
            phase,
            started: tracing::enabled!(target: "cma::desktop::connect", tracing::Level::INFO)
                .then(Instant::now),
            outcome: "cancelled",
            attempt_id: None,
            request_hash: None,
            failure_reason: None,
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            // Fixed internal phase names and scalar durations exclude credential,
            // runtime, user and resource identities from diagnostic output.
            tracing::info!(
                target: "cma::desktop::connect",
                parent: None,
                phase = self.phase,
                elapsed_ms = started.elapsed().as_secs_f64() * 1000.0,
                outcome = self.outcome,
                attempt_id = self.attempt_id.as_ref().map(tracing::field::display),
                request_hash = self.request_hash.as_deref(),
                failure_stage = self.failure_reason.map(|_| self.phase),
                failure_reason = self.failure_reason,
                "desktop connection phase completed"
            );
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum RenewalOutcome {
    Renewed,
    Refused,
    Cancelled,
}

impl RenewalOutcome {
    fn label(self) -> &'static str {
        match self {
            Self::Renewed => "renewed",
            Self::Refused => "refused",
            Self::Cancelled => "cancelled",
        }
    }
}

pub(super) struct Renewal {
    started: Instant,
    started_at: Option<SystemTime>,
    outcome: RenewalOutcome,
}

impl Renewal {
    pub(super) fn start() -> Self {
        Self {
            started: Instant::now(),
            started_at: tracing::enabled!(target: "cma::desktop::renewal", tracing::Level::DEBUG)
                .then(SystemTime::now),
            outcome: RenewalOutcome::Cancelled,
        }
    }

    pub(super) fn finish(mut self, outcome: RenewalOutcome) {
        self.outcome = outcome;
    }
}

impl Drop for Renewal {
    fn drop(&mut self) {
        let elapsed = self.started.elapsed();
        let outcome = self.outcome.label();
        metrics::histogram!("cma_desktop_authority_renewal_seconds", "outcome" => outcome)
            .record(elapsed.as_secs_f64());
        // The release measurement can align these optional intervals to the
        // experiment clock without including an owner or connection identity.
        if let Some(started_at) = self.started_at {
            let started_unix_ms = started_at
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|value| u64::try_from(value.as_millis()).ok());
            tracing::debug!(
                target: "cma::desktop::renewal",
                parent: None,
                started_unix_ms,
                elapsed_ms = elapsed.as_secs_f64() * 1000.0,
                outcome,
                "desktop authority renewal ended"
            );
        }
    }
}

#[cfg(test)]
mod tests;

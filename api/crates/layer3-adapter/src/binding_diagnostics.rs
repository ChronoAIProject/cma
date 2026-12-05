//! Fixed, identity-free diagnostics scoped to one bounded binding attempt.
//! These observations never carry proof, retry effects, or detach pending I/O.
use crate::diagnostic_log::{self, Window, SLOW};
use std::future::Future;
use tokio::time::Instant;

static LOG: Window = Window::new();

pub fn emit_diagnostics() {
    LOG.emit("sandbox binding stages");
}

tokio::task_local! { static DEADLINE: Instant; }

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    DurableRead,
    Adoption,
    NativeIdentity,
    NativeReadiness,
    NativeAssignment,
    TransportWait,
    Status,
    FinalLossObservation,
    InterruptionObservation,
    Transaction,
}

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Self::DurableRead => "durable_read",
            Self::Adoption => "adoption",
            Self::NativeIdentity => "native_identity",
            Self::NativeReadiness => "native_readiness",
            Self::NativeAssignment => "native_assignment",
            Self::TransportWait => "transport_wait",
            Self::Status => "status",
            Self::FinalLossObservation => "final_loss_observation",
            Self::InterruptionObservation => "interruption_observation",
            Self::Transaction => "transaction",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Outcome {
    Complete,
    Absent,
    Refused,
    Unavailable,
    Capacity,
    Conflict,
    Corrupt,
    Superseded,
    NotEligible,
    RecoveryScheduled,
    Failed,
    Deadline,
    Cancelled,
}

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Absent => "absent",
            Self::Refused => "refused",
            Self::Unavailable => "unavailable",
            Self::Capacity => "capacity",
            Self::Conflict => "conflict",
            Self::Corrupt => "corrupt",
            Self::Superseded => "superseded",
            Self::NotEligible => "not_eligible",
            Self::RecoveryScheduled => "recovery_scheduled",
            Self::Failed => "failed",
            Self::Deadline => "deadline",
            Self::Cancelled => "cancelled",
        }
    }
}

/// The deadline is diagnostic context only; the caller owns cancellation.
pub async fn scope<T>(deadline: Instant, operation: impl Future<Output = T>) -> T {
    DEADLINE.scope(deadline, operation).await
}

struct Timing {
    stage: Stage,
    started: Instant,
    deadline: Instant,
    outcome: Option<Outcome>,
}

impl Drop for Timing {
    fn drop(&mut self) {
        let outcome = self.outcome.unwrap_or_else(|| {
            if Instant::now() >= self.deadline {
                Outcome::Deadline
            } else {
                Outcome::Cancelled
            }
        });
        use diagnostic_log::Outcome as LogOutcome;
        let elapsed = self.started.elapsed();
        let kind = match outcome {
            Outcome::Deadline => LogOutcome::Timeout,
            Outcome::Cancelled => LogOutcome::Cancelled,
            Outcome::Refused
            | Outcome::Unavailable
            | Outcome::Capacity
            | Outcome::Conflict
            | Outcome::Corrupt
            | Outcome::Failed => LogOutcome::Failed,
            _ if elapsed >= SLOW => LogOutcome::Slow,
            _ => LogOutcome::Healthy,
        };
        let stage = self.stage.name();
        let outcome = outcome.name();
        let elapsed_ms = elapsed.as_millis() as u64;
        metrics::histogram!("cma_adapter_binding_stage_seconds", "stage" => stage, "outcome" => outcome)
            .record(elapsed.as_secs_f64());
        match LOG.record([stage, outcome, ""], elapsed, kind) {
            Some(tracing::Level::DEBUG) => tracing::debug!(parent: None,
                stage, outcome, elapsed_ms, "sandbox binding stage completed"),
            Some(_) => tracing::warn!(parent: None,
                stage, outcome, elapsed_ms, "sandbox binding stage completed"),
            None => {}
        }
    }
}

/// Preserve the original result, including errors and uncertain effects.
pub async fn measure<T>(
    stage: Stage,
    operation: impl Future<Output = T>,
    classify: impl FnOnce(&T) -> Outcome,
) -> T {
    let mut timing = DEADLINE
        .try_with(|deadline| Timing {
            stage,
            started: Instant::now(),
            deadline: *deadline,
            outcome: None,
        })
        .ok();
    let result = operation.await;
    if let Some(timing) = timing.as_mut() {
        timing.outcome = Some(classify(&result));
    }
    result
}

pub fn adapter_outcome<T>(result: &crate::Result<T>) -> Outcome {
    use crate::AdapterError;
    match result {
        Ok(_) => Outcome::Complete,
        Err(
            AdapterError::RuntimeStartupHold(_)
            | AdapterError::Unavailable(_)
            | AdapterError::InputAuthorityUnavailable(_),
        ) => Outcome::Unavailable,
        Err(AdapterError::AtCapacity(_)) => Outcome::Capacity,
        Err(AdapterError::OperationIdentityConflict(_)) => Outcome::Conflict,
        Err(_) => Outcome::Refused,
    }
}

pub(crate) async fn adapter<T>(
    stage: Stage,
    operation: impl Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    measure(stage, operation, adapter_outcome).await
}

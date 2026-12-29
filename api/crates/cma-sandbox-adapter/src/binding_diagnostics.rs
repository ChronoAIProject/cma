//! Fixed, identity-free diagnostics scoped to one bounded binding attempt.
//! These observations never carry proof, retry effects, or detach pending I/O.
use std::future::Future;
use tokio::time::Instant;

tokio::task_local! { static DEADLINE: Instant; }

pub use cma_sandbox_contract::binding_diagnostics::{Outcome, Stage};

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
        tracing::info!(target: "layer3_adapter::binding_diagnostics", parent: None,
            stage = self.stage.name(), outcome = outcome.name(),
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "sandbox binding stage completed"
        );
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
        Err(AdapterError::AtCapacity(_) | AdapterError::TransactionCleanupCapacityExhausted) => {
            Outcome::Capacity
        }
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

//! Fixed, identity-free diagnostics scoped to one bounded binding attempt.
//! These observations never carry proof, retry effects, or detach pending I/O.
use std::future::Future;
use tokio::time::Instant;

tokio::task_local! { static DEADLINE: Instant; }

use super::{binding_timing_outcome, Outcome, Stage};

/// The deadline is diagnostic context only; the caller owns cancellation.
// formal: blocked — Scope the original diagnostic deadline around the supplied operation. | Tokio task-local and future | Preserve the original result and restore the previous deadline. | binding_diagnostics::scope::tests::binding_scope_preserves_result_and_original_deadline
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
    // formal: blocked — Preserve an observed result, else classify the actual original deadline when the timing is dropped. | Tokio monotonic clock and tracing | Keep the original sampled deadline, stage and elapsed values. | binding_diagnostics::scope::tests::binding_scope_preserves_result_and_original_deadline
    fn drop(&mut self) {
        let outcome = self
            .outcome
            .unwrap_or_else(|| binding_timing_outcome(Instant::now() >= self.deadline));
        tracing::info!(parent: None,
            stage = self.stage.name(), outcome = outcome.name(),
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "sandbox binding stage completed"
        );
    }
}

/// Preserve the original result, including errors and uncertain effects.
// formal: blocked — Classify only the actual scoped operation and preserve its result. | Tokio task-local and caller future | Do not classify without an active scope; retain the exact observation before Drop. | binding_diagnostics::scope::tests::binding_scope_preserves_result_and_original_deadline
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

// formal: blocked — Preserve the original typed result classification. | Sandbox Contract AdapterError | Classify the actual original success, unavailable, capacity, conflict or refusal. | binding_diagnostics::scope::tests::adapter_outcomes_keep_original_refusals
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

// formal: no decision — Forward the original effect and fixed classifier to the same scoped measurement.
pub async fn adapter<T>(
    stage: Stage,
    operation: impl Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    measure(stage, operation, adapter_outcome).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[tokio::test]
    async fn binding_scope_preserves_result_and_original_deadline() {
        let classified = Cell::new(0);
        let result = measure(Stage::Adoption, async { 7 }, |_| {
            classified.set(1);
            Outcome::Complete
        })
        .await;
        assert_eq!(result, 7);
        assert_eq!(classified.get(), 0);
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        let result = scope(deadline, async {
            assert_eq!(DEADLINE.with(|held| *held), deadline);
            let nested = deadline + std::time::Duration::from_secs(1);
            scope(nested, async {
                assert_eq!(DEADLINE.with(|held| *held), nested);
            })
            .await;
            assert_eq!(DEADLINE.with(|held| *held), deadline);
            measure(Stage::Adoption, async { 19 }, |actual| {
                assert_eq!(*actual, 19);
                classified.set(2);
                Outcome::Complete
            })
            .await
        })
        .await;
        assert_eq!(result, 19);
        assert_eq!(classified.get(), 2);
        assert!(DEADLINE.try_with(|_| ()).is_err());
        assert!(matches!(binding_timing_outcome(false), Outcome::Cancelled));
        assert!(matches!(binding_timing_outcome(true), Outcome::Deadline));
    }

    #[test]
    fn adapter_outcomes_keep_original_refusals() {
        use crate::AdapterError;
        assert!(matches!(adapter_outcome(&Ok(())), Outcome::Complete));
        let cases = [
            (AdapterError::Unavailable("fixture".into()), "unavailable"),
            (
                AdapterError::InputAuthorityUnavailable("fixture".into()),
                "unavailable",
            ),
            (AdapterError::AtCapacity("fixture".into()), "capacity"),
            (
                AdapterError::TransactionCleanupCapacityExhausted,
                "capacity",
            ),
            (
                AdapterError::OperationIdentityConflict("fixture".into()),
                "conflict",
            ),
            (AdapterError::AccessRevoked, "refused"),
        ];
        for (error, expected) in cases {
            assert_eq!(adapter_outcome(&Err::<(), _>(error)).name(), expected);
        }
    }
}

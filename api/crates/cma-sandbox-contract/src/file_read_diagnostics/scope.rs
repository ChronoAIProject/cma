//! Request-scoped file-read observations, independent of logging and authority.
use std::{future::Future, sync::Arc, time::Instant};

use super::{
    file_read_elapsed_micros, file_read_result_outcome, file_read_transport_stage,
    FileReadTransport, Outcome, Stage, TransportPhase,
};

/// Only these two exchanges belong to the file-read protocol. Other operations
/// in a shared transport retain their existing behavior without a false label.
// formal: core — Use the proved stage for the actual operation and transport. | file_read_diagnostics::file_read_transport_stage
pub async fn transport<T, E>(
    operation: cma_runtime_wire::wire::WireOperation,
    phase: TransportPhase,
    future: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    use cma_runtime_wire::wire::WireOperation;
    let operation = match operation {
        WireOperation::RuntimeStatus => FileReadTransport::Status,
        WireOperation::ReadAgentFile => FileReadTransport::Read,
        _ => FileReadTransport::Other,
    };
    let Some(stage) = file_read_transport_stage(operation, phase) else {
        return future.await;
    };
    measure(stage, future).await
}

type Observer = Arc<dyn Fn(Stage, Outcome, u64) + Send + Sync>;
tokio::task_local! { static OBSERVER: Observer; }

/// The caller chooses whether to opt in. This scope never changes the result,
/// caches authority, spawns work, or extends the lifetime of a read.
// formal: no decision — Scope the caller observer around the exact future through Tokio.
pub async fn scope<T>(
    observer: impl Fn(Stage, Outcome, u64) + Send + Sync + 'static,
    operation: impl Future<Output = T>,
) -> T {
    OBSERVER.scope(Arc::new(observer), operation).await
}

struct Timing {
    observer: Observer,
    stage: Stage,
    started: Instant,
    outcome: Outcome,
}
impl Drop for Timing {
    // formal: core — Emit the retained stage and outcome with the proved saturated elapsed time. | file_read_diagnostics::file_read_elapsed_micros
    fn drop(&mut self) {
        (self.observer)(
            self.stage,
            self.outcome,
            file_read_elapsed_micros(self.started.elapsed().as_micros()),
        );
    }
}

// formal: core — Use the same stage when the native result succeeds. | file_read_diagnostics::file_read_result_outcome
pub async fn measure<T, E>(
    stage: Stage,
    operation: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    measure_by_result(stage, operation, |_| stage).await
}

// formal: core — Record the proved result outcome and keep both the original return and successful stage selection. | file_read_diagnostics::file_read_result_outcome
pub async fn measure_by_result<T, E>(
    stage: Stage,
    operation: impl Future<Output = Result<T, E>>,
    stage_for_success: impl FnOnce(&T) -> Stage,
) -> Result<T, E> {
    let mut timing = OBSERVER
        .try_with(|observer| Timing {
            observer: observer.clone(),
            stage,
            started: Instant::now(),
            outcome: Outcome::Cancelled,
        })
        .ok();
    let result = operation.await;
    if let Some(timing) = timing.as_mut() {
        if let Ok(value) = &result {
            timing.stage = stage_for_success(value);
        }
        timing.outcome = file_read_result_outcome(&result);
    }
    result
}

#[cfg(test)]
mod tests;

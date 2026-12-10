//! Only definitively aborted transactions may restart from a fresh observation.

use std::time::Duration;

use layer2_core::sandbox::store::SandboxStoreError;

/// Jitter de-synchronizes writers that collided, adding at most 15 ms per retry.
/// The attempt count and error semantics are unchanged.
pub(in crate::store) fn delay(attempt: usize, jitter: u64) -> Duration {
    if attempt == 0 {
        return Duration::ZERO;
    }
    Duration::from_millis(
        (10_u64 << (attempt - 1).min(3)) + (jitter.rotate_left(attempt as u32) & 15),
    )
}

/// Draw fresh jitter for each retry; the first attempt neither draws nor sleeps.
pub(in crate::store) async fn backoff(attempt: usize) {
    if attempt > 0 {
        // Give the competing writer time to commit instead of exhausting all
        // five attempts in one burst. Each retry opens a new snapshot/session.
        let jitter = uuid::Uuid::new_v4().as_u128() as u64;
        tokio::time::sleep(delay(attempt, jitter)).await;
    }
}

/// A background worker can retry at its next sweep after server selection
/// fails. Repeating selection inside one sweep can prevent cooperative drain.
pub(super) fn can_retry_in_sweep(error: &mongodb::error::Error) -> bool {
    !server_selection_failed(error)
}

pub(super) fn server_selection_failed(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::ServerSelection { .. }
    )
}

/// Stop waiting during discovery before the transaction has enlisted a write.
/// Dropping a read-only session cannot leave a document mutation outstanding.
pub(super) async fn discover<T>(
    stop: Option<&tokio::sync::watch::Receiver<bool>>,
    read: impl std::future::Future<Output = T>,
) -> Option<T> {
    match stop {
        Some(stop) => tokio::select! {
            biased;
            () = crate::shutdown::signalled(stop.clone()) => None,
            result = read => Some(result),
        },
        None => Some(read.await),
    }
}

/// Keep the cleanup started by a cancelled read-only terminal command under
/// the worker's custody until the cleanup finishes.
pub(super) async fn finish_discovery<T>(
    stop: Option<&tokio::sync::watch::Receiver<bool>>,
    terminal: impl std::future::Future<Output = T>,
) -> Option<T> {
    match stop {
        Some(stop) => {
            super::transaction_terminal::join_cleanup(discover(Some(stop), terminal)).await
        }
        None => Some(terminal.await),
    }
}

pub(super) async fn transaction_phase<T>(
    worker: &'static str,
    phase: &'static str,
    operation: impl std::future::Future<Output = T>,
) -> T {
    let started = tokio::time::Instant::now();
    tracing::debug!(target: "cma_worker_transactions", worker, phase, "transaction phase entered");
    let result = operation.await;
    tracing::debug!(target: "cma_worker_transactions", worker, phase,
        elapsed_ms = started.elapsed().as_millis(), "transaction phase completed");
    result
}

pub(in crate::store) fn exhausted(last_transient: Option<String>) -> SandboxStoreError {
    // Reaching this branch means every attempt failed before any possible commit
    // or Mongo explicitly labelled the transaction aborted. Unknown commit
    // results return through their separate reconciliation path, never here.
    tracing::warn!(
        reason = last_transient.as_deref().unwrap_or("no driver result"),
        "Conversation transaction contention exhausted the bounded retry budget"
    );
    SandboxStoreError::Conflict
}

#[cfg(test)]
#[path = "contention_tests.rs"]
mod tests;

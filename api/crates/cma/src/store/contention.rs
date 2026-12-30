//! Only definitively aborted transactions may restart from a fresh observation.

use layer2_core::sandbox::store::SandboxStoreError;

pub(crate) use cma_kit_mongo::retry::contention_backoff as backoff;
pub(in crate::store) use cma_kit_mongo::retry::contention_delay as delay;

/// A background worker can retry at its next sweep after server selection
/// fails. Repeating selection inside one sweep can prevent cooperative drain.
pub(super) fn can_retry_in_sweep(error: &mongodb::error::Error) -> bool {
    !server_selection_failed(error)
}

pub(super) use cma_kit_mongo::transactions::server_selection_failed;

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

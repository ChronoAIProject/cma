//! Definitions that move to `cma-core-store`.

use super::*;

/// Keep the cleanup started by a cancelled read-only terminal command under
/// the worker's custody until the cleanup finishes.
pub(in super::super) async fn finish_discovery<T>(
    stop: Option<&tokio::sync::watch::Receiver<bool>>,
    terminal: impl std::future::Future<Output = T>,
) -> Option<T> {
    match stop {
        Some(stop) => {
            super::super::transaction_terminal::join_cleanup(discover(Some(stop), terminal)).await
        }
        None => Some(terminal.await),
    }
}

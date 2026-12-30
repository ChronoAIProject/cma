use std::future::Future;

use layer2_core::trigger_domain::LaunchStoreError;
use mongodb::bson::Timestamp;
use mongodb::{Client, ClientSession};

use crate::launch_store_transaction_rules::{
    settle_launch_reconciliation, LaunchReconciliationError,
};

// formal: no decision — Open the caller's exact Mongo snapshot and wrap the driver's error.
pub async fn snapshot_session(
    client: &Client,
    at: Timestamp,
) -> Result<ClientSession, LaunchStoreError> {
    client
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(|error| LaunchStoreError::Unavailable(error.to_string()))
}

// formal: blocked — Await std::future::Future and render mongodb::error::Error using Display and format! | settle_launch_reconciliation | ambiguous_launch_reconciliation_preserves_readback_and_wait_failure
pub async fn reconcile<T>(
    commit_error: mongodb::error::Error,
    readback: impl Future<Output = Result<Result<T, LaunchStoreError>, String>>,
) -> Result<T, LaunchStoreError> {
    let ambiguous = commit_error.to_string();
    match settle_launch_reconciliation(readback.await, ambiguous) {
        Ok(value) => Ok(value),
        Err(LaunchReconciliationError::Readback(refusal)) => Err(refusal),
        Err(LaunchReconciliationError::Wait { reason, ambiguous }) => Err(
            LaunchStoreError::Unavailable(format!("{reason}; ambiguous commit: {ambiguous}")),
        ),
    }
}

// formal: no decision — Attach the given context and driver error to the missing-timestamp refusal.
pub fn no_operation_time(context: &str, error: mongodb::error::Error) -> LaunchStoreError {
    LaunchStoreError::Unavailable(format!(
        "{context} remained unknown without an operation time: {error}"
    ))
}

// formal: no decision — Attach the given context and error to the unresolved-commit refusal.
pub fn still_unknown(context: &str, error: &str) -> LaunchStoreError {
    LaunchStoreError::Unavailable(format!("{context} remained unknown: {error}"))
}

//! Hold one authorization snapshot without changing its validation or retry budget.

use crate::store::transaction_terminal::{GuardedTerminal as _, KillOnDrop};
use layer2_core::resource_access::{
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceTarget,
};

use super::super::member_write_diagnostics::driver_code;
use super::super::sandbox_mongo::{
    is_transient, start_transaction_with_phase, MongoSandboxStore, WorkFenceAbort,
    TRANSACTION_ATTEMPTS,
};
use super::{snapshot, ReadError};

impl MongoSandboxStore {
    pub(crate) fn with_access_snapshot_session(mut self, enabled: bool) -> Self {
        self.access_snapshot_session = enabled;
        self
    }
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    observe_absence: bool,
) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
    read_with_snapshot_session(
        store,
        target,
        store.access_snapshot_session,
        observe_absence,
    )
    .await
}

pub(super) async fn read_with_snapshot_session(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    snapshot_session: bool,
    observe_absence: bool,
) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
    tracing::debug!(parent: None, snapshot_session, "reading resource authorization snapshot");
    for attempt in 1..=TRANSACTION_ATTEMPTS {
        // The driver starts a session locally; its only error is an invalid
        // option, which no retry can change.
        let mut session = store
            .client
            .start_session()
            .snapshot(snapshot_session)
            .await
            .map_err(|_| ResourceAccessStoreError::Unavailable)?;
        // A cancelled first read can open the server transaction before the
        // driver has marked it as started. Cover that interval through abort.
        let cleanup = (!snapshot_session).then(|| KillOnDrop::arm(&session));
        if !snapshot_session {
            // Starting runs the transaction's first command, the snapshot
            // barrier, and ends the transaction when that fails. A transient
            // failure gets a fresh session within the same attempt budget as a
            // transient read; any other failure is final.
            if let Err(failure) =
                start_transaction_with_phase(&mut session, WorkFenceAbort::BestEffort).await
            {
                if let Some(cleanup) = cleanup {
                    cleanup.disarm();
                }
                tracing::warn!(
                    parent: None,
                    phase = failure.phase,
                    driver_code = driver_code(&failure.error),
                    transient = is_transient(&failure.error),
                    attempt,
                    "authorization read transaction did not start"
                );
                retry_or_unavailable(&failure.error)?;
                continue;
            }
        }
        let result = snapshot::read_with_concern(
            store,
            target,
            &mut session,
            snapshot_session,
            observe_absence,
        )
        .await;
        if let Some(cleanup) = cleanup {
            cleanup.disarm();
        }
        // Reads have no commit receipt to reconcile. Preserve the read result
        // if transaction cleanup fails; the driver still owns session cleanup.
        if !snapshot_session && session.abort_guarded().await.is_err() {
            tracing::warn!(parent: None, "authorization read transaction cleanup failed");
        }
        match result {
            Ok(snapshot) => return Ok(snapshot),
            Err(ReadError::Domain(error)) => return Err(error),
            Err(ReadError::Driver(error)) => retry_or_unavailable(&error)?,
        }
    }
    Err(ResourceAccessStoreError::Unavailable)
}

/// One policy for every driver failure of an authorization read, whether the
/// transaction start or the read itself failed: a failure the driver labels
/// transient gets a fresh attempt within the budget; anything else is final.
fn retry_or_unavailable(error: &mongodb::error::Error) -> Result<(), ResourceAccessStoreError> {
    if is_transient(error) {
        Ok(())
    } else {
        Err(ResourceAccessStoreError::Unavailable)
    }
}

#[cfg(test)]
#[path = "snapshot_session_tests.rs"]
mod tests;

//! Replica-mode desktop claims share the Sandbox's maintenance write fence.
use crate::store::transaction_terminal::GuardedTerminal as _;
#[cfg(test)]
use cma_core_store::sandbox_storage::exclusive_sessions::{exact, stamp};
use cma_core_store::sandbox_storage::exclusive_sessions::{unavailable, ExclusiveSessionError};
use layer2_core::sandbox::store::{DesktopSessionRequest, SandboxStoreError};
use layer3_adapter::DesktopOwnership;
#[cfg(test)]
use mongodb::bson::Document;
use std::time::Duration;

use super::super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome, MongoSandboxStore,
};

pub(super) async fn claim(
    store: &MongoSandboxStore,
    request: &DesktopSessionRequest,
    previous: Option<&DesktopOwnership>,
) -> Result<DesktopOwnership, SandboxStoreError> {
    if request.sandbox_id.as_str().trim().is_empty()
        || request.session_id.trim().is_empty()
        || request.session_id.len() > super::MAX_SESSION_ID_BYTES
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "invalid desktop claim request",
        ));
    }
    if let Some(previous) = previous {
        previous
            .validate()
            .map_err(|_| SandboxStoreError::Conflict)?;
        if previous.sandbox_id != request.sandbox_id.as_str()
            || previous.session_id != request.session_id
            || previous.runtime_id != request.runtime.runtime_id
            || previous.boot_id != request.runtime.boot_id
        {
            return Err(SandboxStoreError::Conflict);
        }
    }
    // The receiver challenge bounds the caller's whole operation as well.
    tokio::time::timeout(
        Duration::from_secs(3),
        transaction(store, request, previous),
    )
    .await
    .map_err(|_| unavailable())?
}

async fn transaction(
    store: &MongoSandboxStore,
    request: &DesktopSessionRequest,
    previous: Option<&DesktopOwnership>,
) -> Result<DesktopOwnership, SandboxStoreError> {
    for attempt in 0..8 {
        let mut session = store
            .client
            .start_session()
            .await
            .map_err(|_| unavailable())?;
        start_transaction(&mut session)
            .await
            .map_err(|_| unavailable())?;
        let result = store
            .core()
            .claim_exclusive_desktop_in(
                request,
                previous,
                &mut session,
                crate::store::work_schema::query,
            )
            .await;
        match result {
            Ok(authority) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    tracing::debug!(renewal = previous.is_some(), "desktop claim committed");
                    return Ok(authority);
                }
                CommitOutcome::Retry(_) => {}
                CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
                    // Never replay an uncertain acquisition. An unobserved claim
                    // expires; no runtime socket is opened without acknowledged authority.
                    tracing::warn!("desktop claim commit uncertain or unavailable");
                    return Err(unavailable());
                }
            },
            Err(error) => {
                if session.abort_guarded().await.is_err() {
                    tracing::warn!("desktop claim transaction abort unavailable");
                }
                match error {
                    ExclusiveSessionError::Domain(error) => return Err(error),
                    ExclusiveSessionError::Driver(error) if is_transient(&error) => {}
                    ExclusiveSessionError::Driver(_) => return Err(unavailable()),
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(1 << attempt.min(5))).await;
    }
    Err(SandboxStoreError::Conflict)
}

pub(super) async fn release(
    store: &MongoSandboxStore,
    authority: &DesktopOwnership,
) -> Result<(), SandboxStoreError> {
    store.core().release_exclusive_desktop(authority).await
}

#[cfg(test)]
mod mongo_tests;

#[cfg(test)]
mod service_tests;

#[cfg(test)]
mod process_tests;

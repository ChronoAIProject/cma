//! Bounded diagnostics for one atomic Workspace initialization.
use std::{cell::Cell, future::Future};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    RuntimeInspection,
    PrepareRpc,
    ReceiptValidation,
    RecoveryRpc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    RepositoryConnectionRequired,
    RepositoryUnavailable,
    RepositoryRefNotFound,
    RepositoryArchiveUnavailable,
    RepositorySourceInvalid,
    RepositorySourceUnavailable,
    RepositorySourceIo,
    WorkspacePrepareIndeterminate,
    WorkspacePrepareOutcomeUnknown,
    WorkspaceRecoveryIneligible,
    WorkspaceRecoveryIoFailed,
    WorkspaceRecoveryPublicationPending,
    WorkspaceRecoveryAttemptFailed,
    Transport,
    Local,
    InvalidReceipt,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub stage: Stage,
    pub code: Code,
    /// Present only when received in a correlated wire failure.
    pub wire_retryable: Option<bool>,
}

tokio::task_local! {
    static OBSERVATION: Cell<Option<Observation>>;
    static INITIALIZING: ();
}

/// Wrap the transport call to the dedicated Workspace initialization route.
pub(crate) async fn initialize_rpc<T>(work: impl Future<Output = T>) -> T {
    if OBSERVATION.try_with(|_| ()).is_ok() {
        INITIALIZING.scope((), work).await
    } else {
        work.await
    }
}

pub(crate) fn native_transport() {
    let _ = INITIALIZING.try_with(|_| {
        record(Observation {
            stage: Stage::PrepareRpc,
            code: Code::Transport,
            wire_retryable: None,
        });
    });
}

pub(crate) fn inspection() {
    record(Observation {
        stage: Stage::RuntimeInspection,
        code: Code::Local,
        wire_retryable: None,
    });
}

pub async fn observe<T>(work: impl Future<Output = T>) -> (T, Option<Observation>) {
    OBSERVATION
        .scope(Cell::new(None), async {
            let result = work.await;
            (result, OBSERVATION.with(Cell::take))
        })
        .await
}

fn record(observation: Observation) {
    let _ = OBSERVATION.try_with(|slot| slot.set(Some(observation)));
}

pub(crate) fn invalid_receipt() {
    record(Observation {
        stage: Stage::ReceiptValidation,
        code: Code::InvalidReceipt,
        wire_retryable: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn records_transport_failures_only_during_workspace_initialization() {
        let (_, observed) = observe(initialize_rpc(async {
            native_transport();
        }))
        .await;
        assert_eq!(
            observed,
            Some(Observation {
                stage: Stage::PrepareRpc,
                code: Code::Transport,
                wire_retryable: None,
            })
        );
        let (_, observed) = observe(async { native_transport() }).await;
        assert_eq!(observed, None);
    }
}

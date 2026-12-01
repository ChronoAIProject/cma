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

/// Record only fixed codes from the correlated reply to a v4 initialization.
pub(crate) fn wire(code: &str, retryable: bool) {
    let code = match code {
        "repository_connection_required" => Code::RepositoryConnectionRequired,
        "repository_unavailable" => Code::RepositoryUnavailable,
        "repository_ref_not_found" => Code::RepositoryRefNotFound,
        "repository_archive_unavailable" => Code::RepositoryArchiveUnavailable,
        "repository_source_invalid" => Code::RepositorySourceInvalid,
        "repository_source_unavailable" => Code::RepositorySourceUnavailable,
        "repository_source_io" => Code::RepositorySourceIo,
        "workspace_prepare_indeterminate" => Code::WorkspacePrepareIndeterminate,
        "workspace_prepare_outcome_unknown" => Code::WorkspacePrepareOutcomeUnknown,
        _ => Code::Unknown,
    };
    record(Observation {
        stage: Stage::PrepareRpc,
        code,
        wire_retryable: Some(retryable),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn observes_only_fixed_codes_for_workspace_replies() {
        for (code, expected) in [
            (
                "repository_source_unavailable",
                Code::RepositorySourceUnavailable,
            ),
            ("workspace_prepare_outcome_unknown suffix", Code::Unknown),
        ] {
            let (_, observed) = observe(async {
                wire(code, false);
            })
            .await;
            let observation = observed.unwrap();
            assert_eq!(
                observation,
                Observation {
                    stage: Stage::PrepareRpc,
                    code: expected,
                    wire_retryable: Some(false)
                }
            );
            let json = serde_json::to_string(&observation).unwrap();
            assert!(!json.contains("suffix"));
        }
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

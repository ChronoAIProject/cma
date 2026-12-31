//! Structured diagnostic evidence for Workspace initialization.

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

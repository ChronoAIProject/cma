//! Retained evidence for never-ready Workspace preparation retries.

use crate::typed_failure::TypedFailure;
use crate::workspace_prepare_observations::WorkspacePrepareObservations;
use cma_runtime_wire::workspace::{WorkspaceReceipt, WorkspaceRequest};
use cma_types::SubjectId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePrepareRecoveryCompletion {
    pub prepared: WorkspaceReceipt,
    pub preserved_path: String,
    pub original_journal_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePrepareRecoveryAttempt {
    pub operation_id: String,
    pub requested_by: SubjectId,
    pub admitted_at: String,
    pub original_failure: TypedFailure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<TypedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion: Option<WorkspacePrepareRecoveryCompletion>,
    /// Source commit verified by the atomic initialization receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialized_source_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observations: Option<Box<WorkspacePrepareObservations>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspacePrepareRecovery {
    pub binding_sha256: String,
    pub original: WorkspaceRequest,
    pub attempts: Vec<WorkspacePrepareRecoveryAttempt>,
}

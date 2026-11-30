//! Lifecycle contracts shared by admission, execution, and guarded writes.

mod admission;
mod lease;
mod status;

pub use admission::{admit, AdmissionDecision, AdmissionRequest, AdmissionState};
pub use lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
pub use status::{AgentStatus, SandboxStatus, WorkspaceStatus, TERMINAL_STATUS_NAMES};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxLifecycle {
    pub status: SandboxStatus,
    /// Retained after clearing the lease so that future operations cannot reuse a fence.
    pub op_fence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_lease: Option<ActiveOpLease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_image: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_dir_tombstones: Vec<String>,
    /// Image to update to after the same-image revive completes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_followup_update: Option<String>,
    #[serde(default)]
    pub owner_slot_released: bool,
}

#[cfg(test)]
mod model_tests;

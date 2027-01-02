//! Lifecycle contracts shared by admission, execution, and guarded writes.

mod admission;

pub use super::status::{AgentStatus, SandboxStatus, WorkspaceStatus, TERMINAL_STATUS_NAMES};
pub use admission::{admit, AdmissionDecision, AdmissionRequest, AdmissionState};
pub use cma_sandbox_domain::lease::startup_custody;
pub use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxLifecycle {
    pub status: SandboxStatus,
    /// Keep the last lease on completion so the next guarded claim can advance its fence.
    /// The lifecycle status determines whether the lease is in flight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_lease: Option<ActiveOpLease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_image: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_dir_tombstones: Vec<String>,
    /// Image to update to after the same-image revive completes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_followup_update: Option<PendingFollowupUpdate>,
    #[serde(default)]
    pub owner_slot_released: bool,
}

/// The immutable image requested after a same-image revival.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PendingFollowupUpdate(String);

impl PendingFollowupUpdate {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for PendingFollowupUpdate {
    type Error = super::SandboxModelError;

    fn try_from(target: String) -> Result<Self, Self::Error> {
        if !crate::profiles::valid_runtime_image(&target) {
            return Err(super::SandboxModelError::invalid_value(
                "sandbox.pending_followup_update",
            ));
        }
        Ok(Self(target))
    }
}

impl From<PendingFollowupUpdate> for String {
    fn from(value: PendingFollowupUpdate) -> Self {
        value.0
    }
}

#[cfg(test)]
mod model_tests;

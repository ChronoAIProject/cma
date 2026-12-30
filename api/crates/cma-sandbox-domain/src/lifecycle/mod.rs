//! Lifecycle contracts shared by admission, execution, and guarded writes.

mod admission;

pub use super::status::{AgentStatus, SandboxStatus, WorkspaceStatus, TERMINAL_STATUS_NAMES};
pub use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
pub use admission::{admit, AdmissionDecision, AdmissionRequest, AdmissionState};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct SandboxLifecycle {
    pub status: SandboxStatus,
    /// Keep the last lease on completion so the next guarded claim can advance its fence.
    /// The lifecycle status determines whether the lease is in flight.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub op_lease: Option<ActiveOpLease>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub rollback_image: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub pending_dir_tombstones: Vec<String>,
    /// Image to update to after the same-image revive completes.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub pending_followup_update: Option<PendingFollowupUpdate>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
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

    // formal: open — The image grammar is verified. Bind this conversion’s exact target and field error.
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

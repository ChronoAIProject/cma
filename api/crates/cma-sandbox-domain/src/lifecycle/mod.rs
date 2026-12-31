//! Lifecycle contracts shared by admission, execution, and guarded writes.

mod admission;

pub use super::status::{AgentStatus, SandboxStatus, WorkspaceStatus, TERMINAL_STATUS_NAMES};
pub use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
pub use admission::{classify_request, AdmissionDecision, AdmissionRequest, AdmissionState};

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pending_update_spec.rs");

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
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(try_from = "String", into = "String"))]
pub struct PendingFollowupUpdate(String);

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl PendingFollowupUpdate {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_update_borrow(self, result)))]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Preserve the supplied image pin or return the lifecycle field error.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_update_result(target, result)))]
    pub fn from_target(target: String) -> Result<Self, super::SandboxModelError> {
        if !crate::profiles::valid_runtime_image(target.as_str()) {
            return Err(super::SandboxModelError::InvalidValue {
                field: "sandbox.pending_followup_update",
            });
        }
        Ok(Self(target))
    }
}

impl TryFrom<String> for PendingFollowupUpdate {
    type Error = super::SandboxModelError;

    // formal: core — Forward the target and its exact conversion result. | PendingFollowupUpdate::from_target
    fn try_from(target: String) -> Result<Self, Self::Error> {
        Self::from_target(target)
    }
}

impl From<PendingFollowupUpdate> for String {
    // formal: no decision — Return the stored image unchanged.
    fn from(value: PendingFollowupUpdate) -> Self {
        value.0
    }
}

#[cfg(test)]
mod model_tests;

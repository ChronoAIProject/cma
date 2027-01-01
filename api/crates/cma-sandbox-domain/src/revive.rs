//! Durable vocabulary for restart-resumable sandbox revival.

use serde::{Deserialize, Serialize};

use crate::typed_failure::TypedFailure;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_spec.rs");

/// Every event that may request revival of a paused sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SandboxReviveCause {
    AgentMessage,
    WorkspaceCreation,
    AgentCreation,
    ExplicitRequest,
    TriggerLaunch,
    ImageDrift,
    RuntimeLost,
}

/// Stable failure codes stored on the Sandbox aggregate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SandboxReviveFailureClass {
    RestoreFailed,
    ProvisioningFailed,
    RuntimeLost,
}

impl SandboxReviveFailureClass {
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures revive_failure_tag_rule(self, result),
    ))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RestoreFailed => "restore_failed",
            Self::ProvisioningFailed => "provisioning_failed",
            Self::RuntimeLost => "runtime_lost",
        }
    }

    // formal: core — Keep the original failure detail and use the checked durable class. | revive::SandboxReviveFailureClass::with_detail
    pub fn typed_failure(self, detail: impl Into<String>) -> TypedFailure {
        self.with_detail(detail.into())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures revive_typed_failure_rule(self, detail@, result),
    ))]
    pub fn with_detail(self, detail: String) -> TypedFailure {
        TypedFailure {
            class: self.as_str().to_owned(),
            detail,
        }
    }
}

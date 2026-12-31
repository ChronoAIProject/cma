//! Durable vocabulary for restart-resumable sandbox revival.

use serde::{Deserialize, Serialize};

use crate::typed_failure::TypedFailure;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxReviveFailureClass {
    RestoreFailed,
    ProvisioningFailed,
    RuntimeLost,
}

impl SandboxReviveFailureClass {
    // formal: open — Prove each retained failure category renders its exact tag.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RestoreFailed => "restore_failed",
            Self::ProvisioningFailed => "provisioning_failed",
            Self::RuntimeLost => "runtime_lost",
        }
    }

    // formal: open — Prove exact class projection and unchanged failure detail.
    pub fn typed_failure(self, detail: impl Into<String>) -> TypedFailure {
        TypedFailure {
            class: self.as_str().into(),
            detail: detail.into(),
        }
    }
}

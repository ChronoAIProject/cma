use serde::{Deserialize, Serialize};

use super::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("execution_spec.rs");

/// Deployment execution policy pinned before a provisioning side effect.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ProvisioningExecution {
    pub command_timeout_seconds: u64,
    pub total_timeout_seconds: u64,
    pub clone_depth: u32,
}

impl Default for ProvisioningExecution {
    // formal: no decision — Construct the fixed provisioning defaults.
    fn default() -> Self {
        Self {
            command_timeout_seconds: 600,
            total_timeout_seconds: 1_800,
            clone_depth: 50,
        }
    }
}

impl ProvisioningExecution {
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures provisioning_execution_valid(*self, result)
    ))]
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if self.command_timeout_seconds == 0
            || self.command_timeout_seconds > 600
            || self.total_timeout_seconds < self.command_timeout_seconds
            || self.total_timeout_seconds > 1_800
            || self.clone_depth == 0
            || self.clone_depth > 1_000
        {
            return Err(SandboxModelError::InvalidValue {
                field: "provisioning.execution",
            });
        }
        Ok(())
    }

    // formal: core — Forward both typed execution observations to validate_provisioning_successor.
    pub fn validate_successor(
        current: Option<Self>,
        next: Option<Self>,
    ) -> Result<(), SandboxModelError> {
        validate_provisioning_successor(current, next)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures provisioning_execution_successor(current, next, result)
))]
pub fn validate_provisioning_successor(
    current: Option<ProvisioningExecution>,
    next: Option<ProvisioningExecution>,
) -> Result<(), SandboxModelError> {
    if let Some(current) = current {
        let Some(next) = next else {
            return Err(SandboxModelError::InvalidValue {
                field: "provisioning.execution",
            });
        };
        if current.command_timeout_seconds != next.command_timeout_seconds
            || current.total_timeout_seconds != next.total_timeout_seconds
            || current.clone_depth != next.clone_depth
        {
            return Err(SandboxModelError::InvalidValue {
                field: "provisioning.execution",
            });
        }
    }
    match next {
        Some(execution) => execution.validate(),
        None => Ok(()),
    }
}

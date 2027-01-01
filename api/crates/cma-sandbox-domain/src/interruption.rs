//! Durable, bounded information explaining an unexpected runtime interruption.
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interruption_spec.rs");

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxInterruptionCause {
    OutOfMemory,
    RuntimeRestarted,
    #[default]
    RuntimeUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxInterruption {
    pub cause: SandboxInterruptionCause,
    pub detected_at: String,
    pub memory_limit_mib: u32,
}

impl SandboxInterruption {
    // formal: core — Pass the read time and the memory limit. | interruption::validate_interruption
    pub fn validate(&self) -> Result<(), crate::SandboxModelError> {
        validate_interruption(
            cma_types::seconds_from_rfc3339(&self.detected_at),
            self.memory_limit_mib,
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interruption_validation_rule(detected_at, memory_limit_mib, result)))]
pub fn validate_interruption(
    detected_at: Option<u64>,
    memory_limit_mib: u32,
) -> Result<(), crate::SandboxModelError> {
    if detected_at.is_none() || memory_limit_mib == 0 {
        return Err(crate::SandboxModelError::InvalidValue {
            field: "sandbox.interruption",
        });
    }
    Ok(())
}

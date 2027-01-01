//! Typed Sandbox error evidence shared across the adapter boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("error_spec.rs");

pub use cma_runtime_wire::{
    agent_skill_install::AgentSkillUpgradeRefusal,
    runtime_failure::{NativeClaimGuardReason, RuntimeCapacityReason, RuntimeContractMismatch},
    wire::v4::InitializeWorkspaceFailureEvidence,
};

pub use crate::runtime_startup::{RuntimeStartupFailure, RuntimeStartupProbe, START_LIMIT};

/// Classification of a runtime startup failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeStartupFailureClass {
    ExitedBeforeServing,
    OutOfMemory,
    Terminated,
}

impl RuntimeStartupFailureClass {
    // Rule — Return the fixed diagnostic label for the observed startup failure class.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_failure_label(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExitedBeforeServing => "exited_before_serving",
            Self::OutOfMemory => "out_of_memory",
            Self::Terminated => "terminated",
        }
    }
}

impl std::fmt::Display for RuntimeStartupFailureClass {
    // formal: core — Write the exact startup failure label through the formatter. | error::RuntimeStartupFailureClass::as_str
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Proven nonzero startup exit of the admitted target runtime container.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(not(verus_keep_ghost), error(
    "target runtime container exited with code {exit_code} before ready (sandbox_uid={sandbox_uid}, pod_uid={pod_uid}, generation={generation})"
))]
pub struct RuntimeTargetStartupExit {
    pub sandbox_uid: String,
    pub pod_uid: String,
    pub generation: u64,
    pub target_image: String,
    pub container_id: String,
    pub exit_code: i32,
    pub reason: Option<String>,
}

mod adapter_error;
pub use adapter_error::{
    from_wire_value, stale_fence_from_conflict, AdapterError, ContextApplication, ContextCategory,
    Result,
};
#[cfg(verus_keep_ghost)]
pub use adapter_error::{
    adapter_context_message_rule, adapter_error_context_rule, adapter_runtime_loss_rule,
    wire_value_error_conversion_rule, native_home_identity_refusal_rule, native_pool_binding_hold_rule,
};
pub use cma_runtime_wire::runtime_failure::capacity::RuntimeCapacityKind;

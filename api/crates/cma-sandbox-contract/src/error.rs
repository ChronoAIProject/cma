//! Typed Sandbox error evidence shared across the adapter boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("error_spec.rs");

use cma_runtime_wire::runtime::RuntimeHandle;
pub use cma_runtime_wire::{
    agent_skill_install::AgentSkillUpgradeRefusal,
    runtime_failure::{NativeClaimGuardReason, RuntimeCapacityReason, RuntimeContractMismatch},
    wire::v4::InitializeWorkspaceFailureEvidence,
};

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

/// Repeated startup failure evidence with an optional process-local probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeStartupFailure<Instant> {
    pub class: RuntimeStartupFailureClass,
    pub consecutive: u32,
    probe: Option<RuntimeStartupProbe<Instant>>,
}

/// Advisory scheduling evidence. The caller supplies its monotonic clock type.
#[derive(Clone, PartialEq, Eq)]
pub struct RuntimeStartupProbe<Instant> {
    pub runtime: RuntimeHandle,
    pub sandbox_id: String,
    pub generation: u64,
    pub next_probe_at: Instant,
}

impl<Instant> std::fmt::Debug for RuntimeStartupProbe<Instant> {
    // formal: no decision — Write the fixed probe type name without its fields.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeStartupProbe")
            .finish_non_exhaustive()
    }
}

impl<Instant> RuntimeStartupFailure<Instant> {
    pub const START_LIMIT: u32 = 3;

    // formal: no decision — Store the supplied class and count without a probe.
    pub fn new(class: RuntimeStartupFailureClass, consecutive: u32) -> Self {
        Self {
            class,
            consecutive,
            probe: None,
        }
    }

    // formal: no decision — Store the supplied advisory probe.
    pub fn with_probe(mut self, probe: RuntimeStartupProbe<Instant>) -> Self {
        self.probe = Some(probe);
        self
    }

    // formal: no decision — Borrow the retained advisory probe.
    pub fn probe(&self) -> Option<&RuntimeStartupProbe<Instant>> {
        self.probe.as_ref()
    }
}

impl<Instant> std::fmt::Display for RuntimeStartupFailure<Instant> {
    // formal: core — Render the startup class label and supplied count. | error::RuntimeStartupFailureClass::as_str
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}; consecutive={}",
            self.class.as_str(),
            self.consecutive
        )
    }
}

/// Proven nonzero startup exit of the admitted target runtime container.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "target runtime container exited with code {exit_code} before ready (sandbox_uid={sandbox_uid}, pod_uid={pod_uid}, generation={generation})"
)]
pub struct RuntimeTargetStartupExit {
    pub sandbox_uid: String,
    pub pod_uid: String,
    pub generation: u64,
    pub target_image: String,
    pub container_id: String,
    pub exit_code: i32,
    pub reason: Option<String>,
}

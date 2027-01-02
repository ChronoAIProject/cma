//! Identity required to pin the original Restart dispatch.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_store_rules_spec.rs");

// Rule — Only an executing Restart can carry the requested fence, Agent slot and matching attachment into pinning.
#[cfg_attr(verus_keep_ghost, verus_spec(provenance =>
    ensures restart_pin_entry_rule(kind, phase, writer, requested, agent, slot, attachment, original, provenance)
))]
pub fn restart_pin_entry<'a, P>(
    kind: MajorOpKind,
    phase: OpExecPhase,
    writer: u64,
    requested: u64,
    agent: &str,
    slot: &str,
    attachment: &str,
    original: Option<&'a P>,
) -> Option<&'a P> {
    if !matches!(kind, MajorOpKind::RestartAgent)
        || !matches!(phase, OpExecPhase::Executing)
        || writer != requested
        || agent != slot
        || attachment != slot
    {
        return None;
    }
    original
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestartPinRuntime<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

// Rule — The held runtime must be the same original Sandbox, generation, Home and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures restart_pin_runtime_rule(left, right, equal)))]
pub fn restart_pin_runtime(left: RestartPinRuntime<'_>, right: RestartPinRuntime<'_>) -> bool {
    left.sandbox == right.sandbox
        && left.generation == right.generation
        && left.home == right.home
        && left.boot == right.boot
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestartPinProvenance<'a> {
    pub originating_fence: u64,
    pub runtime: RestartPinRuntime<'a>,
    pub workspace: Option<&'a str>,
}

// Rule — Before using a stored pin, retain its exact originating fence, runtime and optional Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures restart_pin_provenance_rule(left, right, equal)))]
pub fn restart_pin_provenance(
    left: RestartPinProvenance<'_>,
    right: RestartPinProvenance<'_>,
) -> bool {
    left.originating_fence == right.originating_fence
        && restart_pin_runtime(left.runtime, right.runtime)
        && match (left.workspace, right.workspace) {
            (Some(left), Some(right)) => left == right,
            (None, None) => true,
            _ => false,
        }
}

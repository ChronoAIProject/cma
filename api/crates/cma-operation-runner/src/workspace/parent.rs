//! Compare the parent snapshot witnessed when Workspace work was claimed.

use cma_sandbox_domain::{lease::ActiveOpLease, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("parent_spec.rs");

/// The full recorded runtime binding, including facts that may change without a new runtime ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceRuntimeWitness<'a> {
    pub boot_id: Option<&'a str>,
    pub runtime_id: &'a str,
    pub runtime_version: &'a str,
    pub provision_generation: Option<u64>,
    pub bound_at: &'a str,
}

/// The parent fields independent of its numbered operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceParentWitness<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub runtime: Option<WorkspaceRuntimeWitness<'a>>,
    pub credential_generation: u64,
    pub runtime_high_water: u64,
}

/// Whether the parent was relevant and its witnessed operation still needs checking.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceParentComparison {
    Unrelated,
    Changed,
    CheckOperation,
}

/// Rule — An unrelated Sandbox says nothing about this parent's authority. Only a matching snapshot permits the numbered operation check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_parent_witness_result(original, observed, result)))]
pub fn workspace_parent_witness(
    original: WorkspaceParentWitness<'_>,
    observed: WorkspaceParentWitness<'_>,
) -> WorkspaceParentComparison {
    if original.sandbox_id != observed.sandbox_id {
        return WorkspaceParentComparison::Unrelated;
    }
    if original.status.as_str() != observed.status.as_str()
        || original.owner != observed.owner
        || original.credential_generation != observed.credential_generation
        || original.runtime_high_water != observed.runtime_high_water
    {
        return WorkspaceParentComparison::Changed;
    }
    let same_runtime = match (original.runtime, observed.runtime) {
        (None, None) => true,
        (Some(original), Some(observed)) => {
            let same_boot = match (original.boot_id, observed.boot_id) {
                (None, None) => true,
                (Some(original), Some(observed)) => original == observed,
                _ => false,
            };
            let same_generation =
                match (original.provision_generation, observed.provision_generation) {
                    (None, None) => true,
                    (Some(original), Some(observed)) => original == observed,
                    _ => false,
                };
            same_boot
                && original.runtime_id == observed.runtime_id
                && original.runtime_version == observed.runtime_version
                && same_generation
                && original.bound_at == observed.bound_at
        }
        _ => false,
    };
    if same_runtime {
        WorkspaceParentComparison::CheckOperation
    } else {
        WorkspaceParentComparison::Changed
    }
}

/// Rule — A parent operation witness agrees when both leases are absent or the observed lease retains every field that identifies the authorized attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_parent_operation_result(original, observed, result)))]
pub fn workspace_parent_operation_matches(
    original: Option<&ActiveOpLease>,
    observed: Option<&ActiveOpLease>,
) -> bool {
    match (original, observed) {
        (None, None) => true,
        (Some(original), Some(observed)) => {
            let original = original.observe();
            let observed = observed.observe();
            original.id == observed.id
                && original.kind as u8 == observed.kind as u8
                && original.fence == observed.fence
                && original.owner == observed.owner
                && original.deadline_ms == observed.deadline_ms
                && original.phase as u8 == observed.phase as u8
        }
        _ => false,
    }
}

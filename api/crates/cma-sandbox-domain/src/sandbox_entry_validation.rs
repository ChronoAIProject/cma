//! Validate execution limits before reading the rest of the Sandbox header.

use crate::bootstrap_inputs::provisioning_execution_valid;
use crate::sandbox_validation::{sandbox_header, SandboxHeaderRefusal};
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_entry_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxEntryRefusal {
    Execution,
    Header(SandboxHeaderRefusal),
}

// Rule — Qualify recorded execution bounds before inspecting any of the Sandbox header.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures sandbox_entry_header_result(execution, name, max_workspaces, max_agents, revision, status, failure, result),
))]
pub fn sandbox_entry_header<F>(
    execution: Option<(u64, u64, u32)>,
    name: &str,
    max_workspaces: u8,
    max_agents: u8,
    revision: u64,
    status: SandboxStatus,
    failure: Option<&F>,
) -> Result<(), SandboxEntryRefusal> {
    if let Some((command, total, depth)) = execution {
        if !provisioning_execution_valid(command, total, depth) {
            return Err(SandboxEntryRefusal::Execution);
        }
    }
    match sandbox_header(name, max_workspaces, max_agents, revision, status, failure) {
        Ok(()) => Ok(()),
        Err(refusal) => Err(SandboxEntryRefusal::Header(refusal)),
    }
}

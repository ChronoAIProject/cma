//! Persisted Sandbox shape checks in their original validation order.

use crate::status::SandboxStatus;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxHeaderRefusal {
    Name,
    Limits,
    Revision,
    Failure,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxTailRefusal {
    Runtime,
    Retirement,
    Purge,
}

// Rule — Keep the stored command, total execution and clone depth bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures provisioning_execution_bounds_result(command, total, depth, valid),
))]
pub fn provisioning_execution_bounds(command: u64, total: u64, depth: u32) -> bool {
    command > 0
        && command <= 600
        && total >= command
        && total <= 1_800
        && depth > 0
        && depth <= 1_000
}

// Rule — Check the original name, both limits, revision and exact failure shape in order.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures sandbox_header_result(name, max_workspaces, max_agents, revision, status, failure, refusal),
))]
pub fn sandbox_header<F>(
    name: &str,
    max_workspaces: u8,
    max_agents: u8,
    revision: u64,
    status: SandboxStatus,
    failure: Option<&F>,
) -> Result<(), SandboxHeaderRefusal> {
    if !nonblank(name) || name.as_bytes().len() > 64 {
        return Err(SandboxHeaderRefusal::Name);
    }
    if max_workspaces == 0 || max_workspaces > 16 || max_agents == 0 || max_agents > 16 {
        return Err(SandboxHeaderRefusal::Limits);
    }
    if revision == 0 {
        return Err(SandboxHeaderRefusal::Revision);
    }
    if matches!(status, SandboxStatus::Failed) != failure.is_some() {
        return Err(SandboxHeaderRefusal::Failure);
    }
    Ok(())
}

// Rule — Check the paused runtime, exact retirement presence and purge prerequisite in order.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures sandbox_tail_result(status, runtime, retired, purge, refusal),
))]
pub fn sandbox_tail<R>(
    status: SandboxStatus,
    runtime: Option<&R>,
    retired: Option<&str>,
    purge: Option<&str>,
) -> Result<(), SandboxTailRefusal> {
    if matches!(status, SandboxStatus::Paused) && runtime.is_some() {
        return Err(SandboxTailRefusal::Runtime);
    }
    if matches!(status, SandboxStatus::Retired) != retired.is_some() {
        return Err(SandboxTailRefusal::Retirement);
    }
    if purge.is_some() && retired.is_none() {
        return Err(SandboxTailRefusal::Purge);
    }
    Ok(())
}

// Rule — Rotation custody starts with the original Sandbox, owner and profile identity.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures rotation_sandbox_header_result(sandbox, owner, profile, revision, digest, valid),
))]
pub fn rotation_sandbox_header(
    sandbox: &str,
    owner: &str,
    profile: &str,
    revision: u32,
    digest: &str,
) -> bool {
    nonblank(sandbox)
        && nonblank(owner)
        && nonblank(profile)
        && revision > 0
        && cma_types::resource_access::digest_valid(digest)
}

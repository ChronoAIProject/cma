//! Retain a runtime while the durable Sandbox can still own its observed binding.

use cma_sandbox_domain::status::SandboxStatus;

use crate::rules::byte_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_orphan_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OrphanBinding<'a> {
    pub handle: &'a [u8],
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OrphanRuntimeAuthority<'a> {
    pub status: SandboxStatus,
    pub current: Option<OrphanBinding<'a>>,
    pub suspended_handle: Option<&'a [u8]>,
    pub high_water: u64,
    pub has_provision: bool,
    pub has_live_operation: bool,
    pub has_checkpoint: bool,
    pub home_released: Option<bool>,
}

// Rule — Runtime handle comparison preserves every byte and its exact length.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures orphan_handle_matches_rule(expected, observed, same)))]
pub fn orphan_handle_matches(expected: &[u8], observed: &[u8]) -> bool {
    expected.len() == observed.len() && byte_prefix(expected, observed)
}

// Rule — Keep current, suspended, unfenced and Home-owned runtimes under the original Sandbox authority.
#[cfg_attr(verus_keep_ghost, verus_spec(retain => ensures retain_orphan_runtime_rule(authority, observed_handle, observed_generation, retain)))]
pub fn retain_orphan_runtime(
    authority: &OrphanRuntimeAuthority<'_>,
    observed_handle: &[u8],
    observed_generation: u64,
) -> bool {
    let settled_unbound = authority.current.is_none()
        && matches!(
            authority.status,
            SandboxStatus::Paused | SandboxStatus::Retiring | SandboxStatus::Retired
        )
        && !authority.has_provision
        && !authority.has_live_operation
        && !authority.has_checkpoint;
    let suspended_matches = match authority.suspended_handle {
        Some(handle) => orphan_handle_matches(handle, observed_handle),
        None => false,
    };
    if suspended_matches
        || observed_generation > authority.high_water
        || (observed_generation == authority.high_water && !settled_unbound)
    {
        return true;
    }
    if let Some(binding) = &authority.current {
        if orphan_handle_matches(binding.handle, observed_handle) || binding.generation.is_none() {
            return true;
        }
    }
    byte_prefix(observed_handle, b"agent-sandbox:") && authority.home_released == Some(false)
}

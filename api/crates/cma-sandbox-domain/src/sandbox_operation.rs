//! Match a stored operation to the Sandbox state that can hold its work.

use crate::lease::MajorOpKind;
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_operation_spec.rs");

/// A settled operation may still be stored after the Sandbox stops owning it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_operation_owns_work(status, kind, result)))]
pub fn operation_owns_work(status: SandboxStatus, kind: MajorOpKind) -> bool {
    match status {
        SandboxStatus::Provisioning => {
            matches!(
                kind,
                MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
            )
        }
        SandboxStatus::Pausing => matches!(kind, MajorOpKind::PauseSandbox),
        SandboxStatus::Reviving => matches!(kind, MajorOpKind::ReviveSandbox),
        SandboxStatus::Rotating => matches!(kind, MajorOpKind::UpdateSandboxImage),
        SandboxStatus::Retiring => matches!(kind, MajorOpKind::RetireSandbox),
        SandboxStatus::Active
        | SandboxStatus::Paused
        | SandboxStatus::Failed
        | SandboxStatus::Retired => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_PROVIDER_PLAN_BYTES: usize = 64 * 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_plan_object_rule(entries, result)))]
pub fn provider_plan_object(entries: Option<usize>) -> bool {
    matches!(entries, Some(count) if count != 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_plan_bytes_rule(bytes, result)))]
pub fn provider_plan_bytes(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_PROVIDER_PLAN_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_plan_inputs_rule(required, plan, expected, result)))]
pub fn provider_plan_inputs<'a, Plan>(
    required: bool,
    plan: &'a Plan,
    expected: &'a str,
) -> Option<(&'a Plan, &'a str)> {
    if required {
        Some((plan, expected))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_plan_matches_rule(computed, stored, result)))]
pub fn provider_plan_matches(computed: &str, stored: &str) -> bool {
    computed == stored
}

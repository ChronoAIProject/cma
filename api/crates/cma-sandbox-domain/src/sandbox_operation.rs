//! Match a stored operation to the Sandbox state that can hold its work.

use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use crate::lease::lease_facts;
use crate::runtime_reservation::SandboxRuntimeProvisionReservation;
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_recovery_rule(
    observed, reserved, boot, absent, conversations, source, high_water, receipt, result
)))]
pub fn observed_recovery_valid<Conversation, Receipt>(
    observed: Option<u64>,
    reserved: Option<&SandboxRuntimeProvisionReservation>,
    boot: Option<&String>,
    absent: bool,
    conversations: &[Conversation],
    source: u64,
    high_water: u64,
    receipt: Option<&Receipt>,
) -> bool {
    let Some(generation) = observed else {
        return true;
    };
    reserved.is_none()
        && boot.is_none()
        && absent
        && conversations.is_empty()
        && generation > source
        && generation <= high_water
        && (receipt.is_some() || generation == high_water)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserved_recovery_rule(
    reservation, predecessor, operation, boot, absent, conversations, source, high_water, receipt, result
)))]
pub fn reserved_recovery_valid<Conversation, Receipt>(
    reservation: Option<&SandboxRuntimeProvisionReservation>,
    predecessor: Option<&ActiveOpLease>,
    operation: Option<&ActiveOpLease>,
    boot: Option<&String>,
    absent: bool,
    conversations: &[Conversation],
    source: u64,
    high_water: u64,
    receipt: Option<&Receipt>,
) -> bool {
    let Some(reservation) = reservation else {
        return predecessor.is_none();
    };
    let (Some(previous), Some(current)) = (predecessor, operation) else {
        return false;
    };
    let old = previous.observe();
    let next = current.observe();
    matches!(next.kind, MajorOpKind::UpdateSandboxImage)
        && boot.is_none()
        && absent
        && conversations.is_empty()
        && matches!(old.kind, MajorOpKind::ReviveSandbox)
        && matches!(old.phase, OpExecPhase::Executing)
        && old.id == reservation.operation_id.as_str()
        && old.id != next.id
        && old.origin != 0
        && old.fence.checked_add(1) == Some(next.origin)
        && reservation.generation > source
        && reservation.generation <= high_water
        && (receipt.is_some() || reservation.generation == high_water)
}

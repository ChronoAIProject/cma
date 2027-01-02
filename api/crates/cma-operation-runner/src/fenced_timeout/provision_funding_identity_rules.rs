//! Keep the funding generation and reservation identity bound to the original records.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("provision_funding_identity_rules_spec.rs");

/// Rule — Prefer the pinned provision generation, then the bound generation, then the retained high-water mark with a floor of one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_funding_generation_result(provisioned, bound, high_water, result)))]
pub fn provision_funding_generation(
    provisioned: Option<u64>,
    bound: Option<u64>,
    high_water: u64,
) -> u64 {
    match (provisioned, bound) {
        (Some(generation), _) | (None, Some(generation)) => generation,
        (None, None) if high_water >= 1 => high_water,
        (None, None) => 1,
    }
}

/// Original operation and its saved reservation sequence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FundingReservationSource<'a> {
    pub slot: u64,
    pub funding_operation: &'a str,
    pub source_operation: &'a str,
    pub source_fence: Option<u64>,
}

/// Exact inputs for the existing reservation key codec.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct FundingReservationIdentity<'a> {
    pub slot: u64,
    pub operation: &'a str,
    pub fence: u64,
}

/// Rule — Advance the original reservation slot without overflow and preserve the historical funding-operation fallback only when no originating fence was stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_funding_reservation_result(source, result)))]
pub fn provision_funding_reservation(
    source: FundingReservationSource<'_>,
) -> Option<FundingReservationIdentity<'_>> {
    let Some(slot) = crate::writer::next_revision(source.slot) else {
        return None;
    };
    let (operation, fence) = match source.source_fence {
        Some(fence) => (source.source_operation, fence),
        None => (source.funding_operation, 1),
    };
    Some(FundingReservationIdentity {
        slot,
        operation,
        fence,
    })
}

/// Rule — Accept only the current funding generation and its exact runtime binding, including the historical no-generation case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_funding_runtime_result(generation, saved, binding, pinned, result)))]
pub fn provision_funding_runtime(
    generation: u64,
    saved: u64,
    binding: Option<Option<u64>>,
    pinned: bool,
) -> bool {
    if generation != saved {
        return false;
    }
    match binding {
        None => true,
        Some(Some(bound)) => bound == generation,
        Some(None) => !pinned,
    }
}

/// Exact owner and runtime coordinates read from the parent or original receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FundingRuntimeIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub generation: u64,
}

/// Rule — Billing state belongs to the same owner and Sandbox as the current parent.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures provision_funding_owner_result(owner, sandbox, exact)))]
pub fn provision_funding_owner(owner: (&str, &str), sandbox: (&str, &str)) -> bool {
    owner.0 == owner.1 && sandbox.0 == sandbox.1
}

/// The retained numbered operation or the Sandbox identity for initial funding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FundingOperationSource<'a> {
    Lease(&'a str, u64),
    Initial(&'a str, u64),
}

/// Rule — Preserve the original lease operation and fence; only no lease selects the Sandbox's initial funding marker at fence one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_funding_source_result(sandbox, lease, result)))]
pub fn provision_funding_source<'a>(
    sandbox: &'a str,
    lease: Option<(&'a str, u64)>,
) -> FundingOperationSource<'a> {
    match lease {
        Some((operation, fence)) => FundingOperationSource::Lease(operation, fence),
        None => FundingOperationSource::Initial(sandbox, 1),
    }
}

/// Maximum admitted compute and retained Home capacity for the original quote.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct FundingMaximum {
    pub running: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
}

/// Rule — Quote admitted running capacity, including the retained Home capacity or zero when no Home exists.
#[cfg_attr(verus_keep_ghost, verus_spec(maximum => ensures provision_funding_maximum_result(cpu, memory, home_disk, maximum)))]
pub fn provision_funding_maximum(cpu: u32, memory: u32, home_disk: Option<u32>) -> FundingMaximum {
    let disk_gib = match home_disk {
        Some(capacity) => capacity,
        None => 0,
    };
    FundingMaximum {
        running: true,
        cpu_millis: cpu,
        memory_mib: memory,
        disk_gib,
    }
}

/// Rule — Release the original cutoff only for the same Sandbox, owner and runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provision_funding_runtime_receipt_result(expected, actual, until, result)))]
pub fn provision_funding_runtime_receipt(
    expected: FundingRuntimeIdentity<'_>,
    actual: FundingRuntimeIdentity<'_>,
    until: u64,
) -> Option<u64> {
    if expected.sandbox == actual.sandbox
        && expected.owner == actual.owner
        && expected.generation == actual.generation
    {
        Some(until)
    } else {
        None
    }
}

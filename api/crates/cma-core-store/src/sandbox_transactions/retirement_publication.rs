//! Decide which persisted retirement record may proceed to its seal and finality checks.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use cma_sandbox_domain::lease::lease_facts;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetirementStage {
    CheckFinality,
    ReplayDeadline,
}

/// Qualify the actual lease before reading the seal for either eligible parent status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_stage_result(status, lease, requested_op, result)))]
pub fn retirement_stage<'a>(
    status: SandboxStatus,
    lease: Option<&'a ActiveOpLease>,
    requested_op: &str,
) -> Option<(&'a ActiveOpLease, RetirementStage)> {
    let lease = lease?;
    let observed = lease.observe();
    if !matches!(observed.kind, MajorOpKind::RetireSandbox) || observed.id != requested_op {
        return None;
    }
    match status {
        SandboxStatus::Retiring => Some((lease, RetirementStage::CheckFinality)),
        SandboxStatus::Retired => Some((lease, RetirementStage::ReplayDeadline)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementSealIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub operation: &'a str,
    pub fence: u64,
}

/// Match the stored seal's original identity before reading the admitted fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_seal_identity_result(receipt, sandbox, owner, lease, result)))]
pub fn retirement_seal_identity(
    receipt: RetirementSealIdentity<'_>,
    sandbox: &str,
    owner: &str,
    lease: &ActiveOpLease,
) -> bool {
    let observed = lease.observe();
    receipt.sandbox == sandbox
        && receipt.owner == owner
        && matches!(observed.kind, MajorOpKind::RetireSandbox)
        && receipt.operation == observed.id
        && receipt.fence != 0
        && receipt.fence <= observed.fence
}

/// Require the original admitted fence and the explicit owner-slot release.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_seal_released_result(receipt_fence, admitted_fence, owner_slot_released, result)))]
pub fn retirement_seal_released(
    receipt_fence: u64,
    admitted_fence: u64,
    owner_slot_released: Option<bool>,
) -> bool {
    receipt_fence == admitted_fence && owner_slot_released == Some(true)
}

/// The persisted identity and deadline which an uncertain retirement commit must return.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementPostimage<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub operation: &'a str,
    pub fence: u64,
    pub purge_after: &'a str,
}

/// Confirm only the original terminal write's exact parent and purge deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_readback_result(expected, sandbox, owner, status, purge_after, lease, result)))]
pub fn retirement_readback(
    expected: RetirementPostimage<'_>,
    sandbox: &str,
    owner: &str,
    status: SandboxStatus,
    purge_after: Option<&str>,
    lease: &ActiveOpLease,
) -> bool {
    let observed = lease.observe();
    sandbox == expected.sandbox
        && owner == expected.owner
        && matches!(status, SandboxStatus::Retired)
        && matches!(purge_after, Some(value) if value == expected.purge_after)
        && observed.id == expected.operation
        && observed.fence == expected.fence
}

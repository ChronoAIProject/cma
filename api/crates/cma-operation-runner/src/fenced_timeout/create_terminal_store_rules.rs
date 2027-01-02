//! Decisions shared by the guarded Create terminal writers.

use super::OperationResource;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_terminal_store_rules_spec.rs");

/// The only forward successor uses the executing parent's next revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_forward_revision_result(operation, parent, phase, status, generation, revision, result),
))]
pub fn create_forward_revision(
    operation: &str,
    parent: &str,
    phase: OpExecPhase,
    status: SandboxStatus,
    generation: u64,
    revision: u64,
) -> Option<u64> {
    if operation != parent
        || !matches!(phase, OpExecPhase::Executing)
        || !matches!(status, SandboxStatus::Provisioning)
        || generation != 1
    {
        return None;
    }
    revision.checked_add(1)
}

/// Coordinates from the current claim or from the stored publication attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CreatePublicationAttempt<'a> {
    pub operation: &'a str,
    pub member: &'a str,
    pub fence: i64,
    pub epoch: i64,
    pub deadline_ms: i64,
}

/// Whether to inspect the running registry and whether the prior session can end.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateReservationRecovery {
    Invalid,
    Withhold,
    CheckRunning,
    Recover,
}

/// Check custody before sampling the registry. A returned attempt also has to
/// share the original operation and deadline before its session can end.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_reservation_recovery_result(current, earlier, running, result),
))]
pub fn create_reservation_recovery(
    current: CreatePublicationAttempt<'_>,
    earlier: CreatePublicationAttempt<'_>,
    running: Option<bool>,
) -> CreateReservationRecovery {
    use CreateReservationRecovery::{CheckRunning, Invalid, Recover, Withhold};

    if earlier.fence <= 0
        || earlier.epoch <= 0
        || earlier.member.is_empty()
        || earlier.operation.is_empty()
    {
        return Invalid;
    }
    let older = earlier.fence < current.fence
        || (earlier.fence == current.fence
            && earlier.member == current.member
            && earlier.epoch <= current.epoch);
    if !older {
        return Withhold;
    }
    match running {
        None => CheckRunning,
        Some(false)
            if earlier.operation == current.operation
                && earlier.deadline_ms == current.deadline_ms =>
        {
            Recover
        }
        Some(_) => Withhold,
    }
}

/// Refund the slot only to the Create that originally acquired it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_slot_release_origin_result(resource, kind, phase, operation, admitted_fence, current_fence, result),
))]
pub fn create_slot_release_origin<'a>(
    resource: &OperationResource,
    kind: MajorOpKind,
    phase: OpExecPhase,
    operation: &'a str,
    admitted_fence: u64,
    current_fence: u64,
) -> Option<(&'a str, u64)> {
    if !matches!(resource, OperationResource::Sandbox)
        || !matches!(
            kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        )
        || !matches!(phase, OpExecPhase::FencingRollback)
        || operation.is_empty()
        || admitted_fence == 0
        || admitted_fence > current_fence
    {
        return None;
    }
    Some((operation, admitted_fence))
}

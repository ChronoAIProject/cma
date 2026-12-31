//! Exact custody and recovery routes for numbered update quiescence.

use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource, PhaseBError};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("unpublished_recovery_numbered_rules_spec.rs");

// Rule — Accept only the Sandbox's exact retained executing image-update lease.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures numbered_quiescence_claim_rule(
    resource, observed_sandbox, claimed_sandbox, status, retained, claim, admitted
)))]
pub fn numbered_quiescence_claim(
    resource: &OperationResource,
    observed_sandbox: &str,
    claimed_sandbox: &str,
    status: SandboxStatus,
    retained: Option<&ActiveOpLease>,
    claim: &ActiveOpLease,
) -> bool {
    matches!(resource, OperationResource::Sandbox)
        && observed_sandbox == claimed_sandbox
        && matches!(status, SandboxStatus::Rotating)
        && matches!(claim.observe().kind, MajorOpKind::UpdateSandboxImage)
        && matches!(claim.observe().phase, OpExecPhase::Executing)
        && match retained {
            Some(lease) => {
                lease.renews(claim) && lease.observe().until_ms == claim.observe().until_ms
            }
            None => false,
        }
}

// Rule — Both applied and replayed claims are confirmed. Keep a Store error intact.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_quiescence_confirmation_rule(observed, conflict, result)))]
pub fn numbered_quiescence_confirmation<E>(
    observed: Result<Confirmed<()>, E>,
    conflict: E,
) -> Result<(), E> {
    match observed {
        Ok(Confirmed::Applied(()) | Confirmed::Replayed(())) => Ok(()),
        Ok(Confirmed::StaleFence | Confirmed::Superseded) => Err(conflict),
        Err(error) => Err(error),
    }
}

// Rule — Keep the same retained recovery only when it belongs to the claimed operation.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures numbered_quiescence_recovery_rule(operation, retained, selected)))]
pub fn numbered_quiescence_recovery<'a, T>(
    operation: &str,
    retained: Option<(&str, &'a T, bool)>,
) -> Option<(&'a T, bool)> {
    match retained {
        Some((id, value, settled)) if id == operation => Some((value, settled)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuiescenceStoreFailure {
    Conflict,
    Corrupt,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuiescenceFailureRoute {
    CustodyLost,
    ExternalAction,
    Transient,
}

// Rule — Conflict loses custody. Corrupt provider or model data uses the external-action budget.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures numbered_quiescence_failure_rule(failure, route)))]
pub fn numbered_quiescence_failure(failure: QuiescenceStoreFailure) -> QuiescenceFailureRoute {
    match failure {
        QuiescenceStoreFailure::Conflict => QuiescenceFailureRoute::CustodyLost,
        QuiescenceStoreFailure::Corrupt => QuiescenceFailureRoute::ExternalAction,
        QuiescenceStoreFailure::Other => QuiescenceFailureRoute::Transient,
    }
}

// Rule — Preserve the shared policy's exact retry delay, or stop at its parked result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_quiescence_retry_rule(parked, delay, result)))]
pub fn numbered_quiescence_retry<Delay, Wake>(
    parked: bool,
    delay: Delay,
) -> PhaseBError<Delay, Wake> {
    if parked {
        PhaseBError::Fatal
    } else {
        PhaseBError::RetryAfter(delay)
    }
}

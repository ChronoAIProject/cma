//! Eligibility for requesting Pause, requesting Revive and cancelling an executing Pause.

use crate::lease::{ActiveOpLease, OpExecPhase};
use crate::lifecycle_blocker::SandboxLifecycleBlocker;
use crate::sandbox_operation::operation_owns_work;
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_eligibility_spec.rs");

/// Check Active and runtime presence before checkpoint and work blockers.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pause_eligibility_rule(status, has_runtime, capture, pending_credential, claimed_work, result),
))]
pub fn check_pause_eligibility(
    status: SandboxStatus,
    has_runtime: bool,
    capture: bool,
    pending_credential: bool,
    claimed_work: bool,
) -> Result<(), SandboxLifecycleBlocker> {
    if !matches!(status, SandboxStatus::Active) || !has_runtime {
        Err(SandboxLifecycleBlocker::NotActive)
    } else if capture {
        Err(SandboxLifecycleBlocker::CheckpointInProgress)
    } else if pending_credential || claimed_work {
        Err(SandboxLifecycleBlocker::WorkInProgress)
    } else {
        Ok(())
    }
}

/// Revive requires Paused and settled work and credential delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures revive_eligibility_rule(status, claimed_work, pending_credential, result),
))]
pub fn check_revive_eligibility(
    status: SandboxStatus,
    claimed_work: bool,
    pending_credential: bool,
) -> Result<(), SandboxLifecycleBlocker> {
    if !matches!(status, SandboxStatus::Paused) {
        Err(SandboxLifecycleBlocker::NotPaused)
    } else if claimed_work || pending_credential {
        Err(SandboxLifecycleBlocker::WorkInProgress)
    } else {
        Ok(())
    }
}

/// Cancellation can fence only the executing operation of a Pausing Sandbox with its runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures pause_cancellation_eligibility_rule(status, has_runtime, lease, allowed),
))]
pub fn pause_cancellation_eligible(
    status: SandboxStatus,
    has_runtime: bool,
    lease: Option<&ActiveOpLease>,
) -> bool {
    if !matches!(status, SandboxStatus::Pausing) || !has_runtime {
        return false;
    }
    let Some(lease) = lease else {
        return false;
    };
    let custody = lease.observe();
    operation_owns_work(status, custody.kind) && matches!(custody.phase, OpExecPhase::Executing)
}

/// What to write after an executing Pause admits cancellation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseCancellationPlan {
    pub phase: OpExecPhase,
    /// The caller reports exhaustion in its staged copy, after scheduling rollback.
    pub revision: Option<u64>,
}

/// Decide whether the actual Pause and timestamp may schedule rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pause_cancellation_plan_rule(status, has_runtime, lease, at, revision, result),
))]
pub fn plan_pause_cancellation(
    status: SandboxStatus,
    has_runtime: bool,
    lease: Option<&ActiveOpLease>,
    at: &str,
    revision: u64,
) -> Result<PauseCancellationPlan, crate::SandboxModelError> {
    if !pause_cancellation_eligible(status, has_runtime, lease)
        || cma_types::seconds_from_rfc3339(at).is_none()
    {
        return Err(crate::SandboxModelError::InvalidValue {
            field: "sandbox.pause_cancellation",
        });
    }
    Ok(PauseCancellationPlan {
        phase: OpExecPhase::FencingRollback,
        revision: revision.checked_add(1),
    })
}

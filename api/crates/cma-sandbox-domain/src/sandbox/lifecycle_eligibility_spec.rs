use crate::lease::lease_facts;
use cma_types::clock::checked::timestamp;
use vstd::string::StringSliceAdditionalSpecFns;
use crate::sandbox_operation::sandbox_operation_owns_work;

verus! {

pub open spec fn pause_eligibility_rule(
    status: SandboxStatus, has_runtime: bool, capture: bool, pending_credential: bool,
    claimed_work: bool, result: Result<(), SandboxLifecycleBlocker>,
) -> bool {
    result == if !(status is Active && has_runtime) {
        Err(SandboxLifecycleBlocker::NotActive)
    } else if capture {
        Err(SandboxLifecycleBlocker::CheckpointInProgress)
    } else if pending_credential || claimed_work {
        Err(SandboxLifecycleBlocker::WorkInProgress)
    } else {
        Ok(())
    }
}

pub open spec fn revive_eligibility_rule(
    status: SandboxStatus, claimed_work: bool, pending_credential: bool,
    result: Result<(), SandboxLifecycleBlocker>,
) -> bool {
    result == if !(status is Paused) {
        Err(SandboxLifecycleBlocker::NotPaused)
    } else if claimed_work || pending_credential {
        Err(SandboxLifecycleBlocker::WorkInProgress)
    } else {
        Ok(())
    }
}

pub open spec fn pause_cancellation_eligibility_rule(
    status: SandboxStatus, has_runtime: bool, lease: Option<&ActiveOpLease>, allowed: bool,
) -> bool {
    allowed <==> status is Pausing && has_runtime && lease is Some
        && sandbox_operation_owns_work(status, lease_facts(lease->0).1, true)
        && lease_facts(lease->0).7 is Executing
}

pub open spec fn pause_cancellation_plan_rule(
    status: SandboxStatus, has_runtime: bool, lease: Option<&ActiveOpLease>, at: &str, revision: u64,
    result: Result<PauseCancellationPlan, crate::SandboxModelError>,
) -> bool {
    let allowed = pause_cancellation_eligibility_rule(status, has_runtime, lease, true)
        && !timestamp(at.spec_bytes(), None);
    if allowed {
        result is Ok && result->Ok_0.phase is FencingRollback
            && result->Ok_0.revision == if revision == u64::MAX { None } else { Some((revision + 1) as u64) }
    } else {
        result == Err(crate::SandboxModelError::InvalidValue { field: "sandbox.pause_cancellation" })
    }
}

} // verus!

use super::{RetirementCredentialRecovery, SandboxWorkLease, RETIREMENT_STOPPED};
use crate::store::runtime_activity::activity_ids_ordered;
use crate::SandboxModelError;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_schedule_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures sandbox_work_reset_rule(final(ready_at), *final(attempts), final(lease), requested),
))]
pub fn reset_sandbox_work(
    ready_at: &mut String,
    attempts: &mut u32,
    lease: &mut Option<SandboxWorkLease>,
    requested: String,
) {
    *ready_at = requested;
    *attempts = 0;
    *lease = None;
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures sandbox_work_settlement_rule(final(recovery), final(ready_at), *final(attempts), final(lease), requested),
))]
pub fn settle_sandbox_work(
    recovery: &mut Option<RetirementCredentialRecovery>,
    ready_at: &mut String,
    attempts: &mut u32,
    lease: &mut Option<SandboxWorkLease>,
    requested: String,
) {
    *recovery = None;
    reset_sandbox_work(ready_at, attempts, lease, requested);
}

#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures sandbox_work_due_rule(ready_at, lease, now, due)))]
pub fn sandbox_work_due(ready_at: &str, lease: &Option<SandboxWorkLease>, now: &str) -> bool {
    if ready_at == RETIREMENT_STOPPED || activity_ids_ordered(now.as_bytes(), ready_at.as_bytes()) {
        return false;
    }
    match lease {
        None => true,
        Some(lease) => !activity_ids_ordered(now.as_bytes(), lease.expires_at.as_str().as_bytes()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(owns => ensures sandbox_work_owner_rule(lease, holder, fence, owns)))]
pub fn sandbox_work_owns(lease: &Option<SandboxWorkLease>, holder: &str, fence: u64) -> bool {
    match lease {
        Some(lease) => lease.holder.as_str() == holder && lease.fence == fence,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_work_claim_rule(
    ready_at, old(lease), *old(next_fence), holder, now, expires_at, final(lease), *final(next_fence), result,
)))]
pub fn claim_sandbox_work(
    ready_at: &str,
    lease: &mut Option<SandboxWorkLease>,
    next_fence: &mut u64,
    holder: String,
    now: &str,
    expires_at: String,
) -> Result<u64, SandboxModelError> {
    if !nonblank(holder.as_str())
        || !activity_ids_ordered(now.as_bytes(), expires_at.as_str().as_bytes())
        || !sandbox_work_due(ready_at, lease, now)
    {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.work.lease",
        });
    }
    let fence = *next_fence;
    let Some(successor) = fence.checked_add(1) else {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.work.next_fence",
        });
    };
    *next_fence = successor;
    *lease = Some(SandboxWorkLease {
        holder,
        fence,
        expires_at,
    });
    Ok(fence)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_work_retry_rule(
    old(lease), *old(attempts), old(ready_at), holder, fence, next_ready_at,
    final(lease), *final(attempts), final(ready_at), result,
)))]
pub fn retry_sandbox_work(
    lease: &mut Option<SandboxWorkLease>,
    attempts: &mut u32,
    ready_at: &mut String,
    holder: &str,
    fence: u64,
    next_ready_at: String,
) -> Result<(), SandboxModelError> {
    if !sandbox_work_owns(lease, holder, fence) {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.work.fence",
        });
    }
    let Some(next_attempt) = attempts.checked_add(1) else {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.work.attempts",
        });
    };
    *attempts = next_attempt;
    *ready_at = next_ready_at;
    *lease = None;
    Ok(())
}

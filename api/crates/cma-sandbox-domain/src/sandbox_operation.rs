//! Match a stored operation to the Sandbox state that can hold its work.

use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::status::SandboxStatus;
use crate::provision::SandboxWorkLease;
use crate::runtime_binding::RuntimeBinding;
use crate::sandbox::launch_recovery::valid_safe_text;
use cma_types::seconds_from_rfc3339;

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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_operation_rule(status, lease, result)))]
pub fn in_flight_lease(
    status: SandboxStatus,
    lease: Option<&ActiveOpLease>,
) -> Option<&ActiveOpLease> {
    let lease = lease?;
    if operation_owns_work(status, lease.observe().kind) {
        Some(lease)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hydrate_operation_rule(previous, replacement, failure, result)))]
pub fn hydrate_operation(
    previous: Option<&ActiveOpLease>,
    replacement: Option<ActiveOpLease>,
    failure: Option<(u64, &'static str)>,
) -> (Option<ActiveOpLease>, Option<(u64, &'static str)>) {
    let unchanged = match (previous, replacement.as_ref()) {
        (Some(old), Some(new)) => old.same_retained_custody(new),
        (None, None) => true,
        _ => false,
    };
    (replacement, if unchanged { failure } else { None })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_claim_rule(status, lease, result)))]
pub fn lifecycle_claim(
    status: SandboxStatus,
    lease: Option<&ActiveOpLease>,
) -> Option<&ActiveOpLease> {
    let lease = in_flight_lease(status, lease)?;
    let observed = lease.observe();
    if matches!(observed.phase, OpExecPhase::Executing)
        && matches!(observed.kind, MajorOpKind::PauseSandbox | MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage)
    {
        Some(lease)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_authority_rule(status, lease, holder, fence, result)))]
pub fn lifecycle_authorizes(
    status: SandboxStatus,
    lease: Option<&ActiveOpLease>,
    holder: &str,
    fence: u64,
) -> bool {
    let Some(lease) = lifecycle_claim(status, lease) else {
        return false;
    };
    let observed = lease.observe();
    observed.owner == holder && observed.fence == fence
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_lease_header_rule(lease, result)))]
pub fn numbered_lease_header_valid(lease: &ActiveOpLease) -> bool {
    let observed = lease.observe();
    crate::first_message_shape::valid_first_message_text(observed.id, 256)
        && !observed.id.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == numbered_control(c)))]
            |c: char| matches!(c, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
        && cma_types::nonblank(observed.owner)
        && (1..=observed.fence).contains(&observed.origin)
        && observed.deadline_ms > 0
        && observed.until_ms > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_home_ready_rule(status, attachment, recovery, result)))]
pub fn numbered_home_ready<Attachment, Recovery>(
    status: SandboxStatus,
    attachment: Option<&Attachment>,
    recovery: Option<&Recovery>,
) -> bool {
    attachment.is_some()
        && (!matches!(status, SandboxStatus::Pausing | SandboxStatus::Reviving) || recovery.is_some())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_runtime_binding_rule(binding, at, result)))]
pub fn lifecycle_binding_matches(binding: &RuntimeBinding, at: &str) -> bool {
    binding.valid_boot_id()
        && valid_safe_text(binding.runtime_id.as_str(), 512)
        && valid_safe_text(binding.runtime_version.as_str(), 512)
        && binding.bound_at.as_str() == at
        && seconds_from_rfc3339(binding.bound_at.as_str()).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleRetry {
    pub ready_at: String,
    pub updated_at: String,
    pub attempts: u32,
    pub revision: u64,
    pub worker: Option<SandboxWorkLease>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_retry_rule(
    status, lease, holder, fence, ready_at@, updated_at@, attempts, revision, result
)))]
pub fn plan_lifecycle_retry(
    status: SandboxStatus,
    lease: Option<&ActiveOpLease>,
    holder: &str,
    fence: u64,
    ready_at: String,
    updated_at: String,
    attempts: u32,
    revision: u64,
) -> Option<LifecycleRetry> {
    if !lifecycle_authorizes(status, lease, holder, fence)
        || seconds_from_rfc3339(ready_at.as_str()).is_none()
        || seconds_from_rfc3339(updated_at.as_str()).is_none()
    {
        return None;
    }
    Some(LifecycleRetry {
        attempts: attempts.checked_add(1)?,
        ready_at,
        worker: None,
        revision: revision.checked_add(1)?,
        updated_at,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleClaimStart<'a> {
    lease: &'a ActiveOpLease,
    revision: u64,
    next_revision: u64,
    ready_at: String,
    updated_at: String,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_claim_start_rule(
    status, lease, holder, fence, revision, ready_at@, updated_at@, result
)))]
pub fn begin_lifecycle_write<'a>(
    status: SandboxStatus,
    lease: Option<&'a ActiveOpLease>,
    holder: &str,
    fence: u64,
    revision: u64,
    ready_at: String,
    updated_at: String,
) -> Option<LifecycleClaimStart<'a>> {
    if !lifecycle_authorizes(status, lease, holder, fence)
        || seconds_from_rfc3339(ready_at.as_str()).is_none()
        || seconds_from_rfc3339(updated_at.as_str()).is_none()
    {
        return None;
    }
    Some(LifecycleClaimStart {
        lease: lease?,
        revision,
        next_revision: revision.checked_add(1)?,
        ready_at,
        updated_at,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecycleSchedule {
    Reset(String),
    Settle(String),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LifecycleClaimUpdate {
    pub revision: u64,
    pub updated_at: String,
    pub schedule: LifecycleSchedule,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_claim_finish_rule(
    start, status, lease, revision, result
)))]
pub fn finish_lifecycle_write(
    start: LifecycleClaimStart<'_>,
    status: SandboxStatus,
    lease: Option<&ActiveOpLease>,
    revision: u64,
) -> Option<LifecycleClaimUpdate> {
    let lease = lease?;
    if !start.lease.same_retained_custody(lease) {
        return None;
    }
    let schedule = if operation_owns_work(status, lease.observe().kind) {
        LifecycleSchedule::Reset(start.ready_at)
    } else {
        LifecycleSchedule::Settle(start.ready_at)
    };
    if revision != start.revision && revision != start.next_revision {
        return None;
    }
    Some(LifecycleClaimUpdate {
        revision: start.next_revision,
        updated_at: start.updated_at,
        schedule,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures lifecycle_cancel_rule(
        *final(failed), *final(unpublished), *final(attempted),
        *final(recovery), *final(provision), *final(notice),
    )
))]
pub fn cancel_retained_operation<Failed, Unpublished, Recovery, Provision>(
    failed: &mut Option<Failed>,
    unpublished: &mut Option<Unpublished>,
    attempted: &mut bool,
    recovery: &mut Option<Recovery>,
    provision: &mut Option<Provision>,
    notice: &mut Option<String>,
) {
    *failed = None;
    *unpublished = None;
    *attempted = false;
    *recovery = None;
    *provision = None;
    *notice = None;
}

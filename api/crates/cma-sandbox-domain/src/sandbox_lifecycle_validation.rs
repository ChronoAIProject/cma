//! Validation of persisted numbered lifecycle, recovery and Home metadata.

use crate::home_recovery::resume_notice_valid;
use crate::lease::{LeaseObservation, MajorOpKind};
use crate::status::SandboxStatus;
use cma_types::{nonblank, seconds_from_rfc3339};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_lifecycle_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum NumberedLifecycle<'a, 'row> {
    Outside(Option<&'a LeaseObservation<'row>>),
    Required(&'a LeaseObservation<'row>),
}

// Rule — Require a numbered operation in the transitional states and preserve the exact held lease.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures numbered_lifecycle_result(status, held, route),
))]
pub fn numbered_lifecycle<'a, 'row>(
    status: SandboxStatus,
    held: Option<&'a LeaseObservation<'row>>,
) -> Result<NumberedLifecycle<'a, 'row>, ()> {
    let numbered = match held {
        Some(lease)
            if matches!(
                lease.kind,
                MajorOpKind::PauseSandbox
                    | MajorOpKind::ReviveSandbox
                    | MajorOpKind::UpdateSandboxImage
            ) =>
        {
            Some(lease)
        }
        _ => None,
    };
    if matches!(
        status,
        SandboxStatus::Pausing | SandboxStatus::Reviving | SandboxStatus::Rotating
    ) {
        match numbered {
            Some(lease) => Ok(NumberedLifecycle::Required(lease)),
            None => Err(()),
        }
    } else {
        Ok(NumberedLifecycle::Outside(numbered))
    }
}

// Rule — Validate the original operation key, owner, origin fence and recorded time limits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures numbered_lifecycle_lease_result(lease, valid),
))]
pub fn numbered_lifecycle_lease(lease: &LeaseObservation<'_>) -> bool {
    nonblank(lease.id)
        && lease.id.as_bytes().len() <= 256
        && !lease.id.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == control_character(c)))]
            |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
        )
        && nonblank(lease.owner)
        && lease.origin > 0
        && lease.origin <= lease.fence
        && lease.deadline_ms > 0
        && lease.until_ms > 0
}

// Rule — A numbered operation needs a live attachment and Pause or Revive also needs retained recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures numbered_lifecycle_home_result(status, home, recovery, valid),
))]
pub fn numbered_lifecycle_home<H, R>(
    status: SandboxStatus,
    home: Option<(bool, Option<H>)>,
    recovery: Option<&R>,
) -> bool {
    matches!(home, Some((false, Some(_))))
        && (!matches!(status, SandboxStatus::Pausing | SandboxStatus::Reviving)
            || recovery.is_some())
}

// Rule — Only the retained numbered image rotation may have attempted unpublished recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures lifecycle_recovery_attempt_result(attempted, numbered, valid),
))]
pub fn lifecycle_recovery_attempt(
    attempted: bool,
    numbered: Option<&LeaseObservation<'_>>,
) -> bool {
    !attempted
        || matches!(numbered, Some(lease) if matches!(lease.kind, MajorOpKind::UpdateSandboxImage))
}

// Rule — A failed update cannot be held by a rotating Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures lifecycle_update_failure_result(status, failed_at, valid),
))]
pub fn lifecycle_update_failure(status: SandboxStatus, failed_at: Option<&str>) -> bool {
    !matches!(status, SandboxStatus::Rotating) || failed_at.is_none()
}

// Rule — A pause resume notice requires the exact interrupted Revive or image recovery route.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures lifecycle_home_recovery_result(status, numbered, pause, interruption, unpublished, attempted, valid),
))]
pub fn lifecycle_home_recovery<P, I, U>(
    status: SandboxStatus,
    numbered: Option<&LeaseObservation<'_>>,
    pause: Option<&P>,
    interruption: Option<&I>,
    unpublished: Option<&U>,
    attempted: bool,
) -> bool {
    if numbered.is_none() && !matches!(status, SandboxStatus::Paused) {
        return false;
    }
    if pause.is_none() {
        return true;
    }
    match numbered {
        Some(lease) => match lease.kind {
            MajorOpKind::ReviveSandbox => interruption.is_some(),
            MajorOpKind::UpdateSandboxImage => unpublished.is_some() || attempted,
            _ => false,
        },
        None => false,
    }
}

// Rule — Retain Home for live runtime, limit release to terminal custody, and require release on retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures lifecycle_retained_home_result(status, runtime, attachment, released, receipt, pool, valid),
))]
pub fn lifecycle_retained_home<R, H, P, V>(
    status: SandboxStatus,
    runtime: Option<&R>,
    attachment: Option<H>,
    released: bool,
    receipt: Option<&P>,
    pool: Option<&V>,
) -> bool {
    let can_release = matches!(status, SandboxStatus::Retiring | SandboxStatus::Retired)
        || (matches!(status, SandboxStatus::Failed)
            && runtime.is_none()
            && receipt.is_none()
            && pool.is_none());
    (runtime.is_none() || attachment.is_some())
        && (!released || can_release)
        && (!matches!(status, SandboxStatus::Retired) || released)
}

// Rule — Require positive authority and accept a missing or canonical last capture stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures lifecycle_capture_stamp_result(authority, completed, valid),
))]
pub fn lifecycle_capture_stamp(authority: u64, completed: Option<&str>) -> bool {
    if authority == 0 {
        return false;
    }
    match completed {
        Some(time) => seconds_from_rfc3339(time).is_some(),
        None => true,
    }
}

// Rule — A pause notice belongs to lifecycle states, and Paused needs a checkpoint or Home recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures lifecycle_pause_result(status, notice, checkpoint, recovery, valid),
))]
pub fn lifecycle_pause<C, R>(
    status: SandboxStatus,
    notice: Option<&str>,
    checkpoint: Option<&C>,
    recovery: Option<&R>,
) -> bool {
    resume_notice_valid(notice)
        && (notice.is_none()
            || matches!(
                status,
                SandboxStatus::Pausing
                    | SandboxStatus::Paused
                    | SandboxStatus::Reviving
                    | SandboxStatus::Rotating
            ))
        && (!matches!(status, SandboxStatus::Paused) || checkpoint.is_some() || recovery.is_some())
}

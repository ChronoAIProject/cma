use cma_types::{nonblank, seconds_from_rfc3339};

use crate::lease::{ActiveOpLease, LeaseObservation, MajorOpKind};
use crate::status::SandboxStatus;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_LIFECYCLE_OPERATION_ID_BYTES: usize = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_PAUSED_NOTICE_BYTES: usize = 512;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NumberedLifecycleHome {
    pub released: bool,
    pub has_receipt: bool,
}

// Rule — Refuse invalid lease or Home custody before observing status, then require recovery while Pausing or Reviving.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires numbered_status_observation_defined(&lease, home, status),
    ensures numbered_lifecycle_rule(&lease, home, has_recovery, status, result),
))]
pub fn check_numbered_lifecycle(
    lease: LeaseObservation<'_>,
    home: Option<NumberedLifecycleHome>,
    has_recovery: bool,
    status: impl FnOnce() -> SandboxStatus,
) -> Result<(), SandboxModelError> {
    if !nonblank(lease.id)
        || lease.id.as_bytes().len() > MAX_LIFECYCLE_OPERATION_ID_BYTES
        || lifecycle_text_has_control(lease.id)
        || !nonblank(lease.owner)
        || !(1..=lease.fence).contains(&lease.origin)
        || lease.deadline_ms <= 0
        || lease.until_ms <= 0
        || !matches!(
            home,
            Some(NumberedLifecycleHome {
                released: false,
                has_receipt: true
            })
        )
    {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle",
        });
    }
    if matches!(status(), SandboxStatus::Pausing | SandboxStatus::Reviving) && !has_recovery {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle",
        });
    }
    Ok(())
}

// Rule — Permit an absent notice or nonblank text of at most 512 UTF-8 bytes without control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(invalid => ensures paused_notice_rule(notice, invalid)))]
pub fn paused_notice_is_invalid(notice: Option<&str>) -> bool {
    match notice {
        None => false,
        Some(notice) => {
            !nonblank(notice)
                || notice.as_bytes().len() > MAX_PAUSED_NOTICE_BYTES
                || lifecycle_text_has_control(notice)
        }
    }
}

// Rule — Detect exactly Unicode C0 and C1 control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures lifecycle_control_text_rule(text, found)))]
pub fn lifecycle_text_has_control(text: &str) -> bool {
    text.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == lifecycle_control(scalar)))]
        |scalar: char| matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
    )
}

/// Select an attached Home at a positive high-water generation before asking the
/// provider for its identity. Keep a suspended generation if one was recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recovery_identity_is_defined(home, high_water, identify),
    ensures home_recovery_source_rule(home, high_water, suspended_generation, identify, result),
))]
pub fn select_home_recovery_source<A>(
    home: Option<Option<A>>,
    high_water: u64,
    suspended_generation: Option<u64>,
    identify: impl FnOnce(A) -> Option<String>,
) -> Result<Option<(String, u64)>, SandboxModelError> {
    let invalid = Err(SandboxModelError::InvalidValue {
        field: "sandbox.home_recovery",
    });
    let attachment = match home {
        None => return Ok(None),
        Some(None) => return invalid,
        Some(Some(attachment)) => attachment,
    };
    if high_water == 0 {
        return invalid;
    }
    let Some(identity) = identify(attachment) else {
        return invalid;
    };
    let generation = match suspended_generation {
        Some(recorded) => recorded,
        None => high_water,
    };
    Ok(Some((identity, generation)))
}

/// Clear exactly the retained fields owned by the cancelled lifecycle operation.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures lifecycle_cancellation_rule(
    final(failed_provision), final(unpublished_recovery), *final(unpublished_recovery_attempted),
    final(home_recovery), final(runtime_provision), final(paused_notice),
)))]
pub fn clear_cancelled_operation<Failed, Unpublished, Recovery, Provision>(
    failed_provision: &mut Option<Failed>,
    unpublished_recovery: &mut Option<Unpublished>,
    unpublished_recovery_attempted: &mut bool,
    home_recovery: &mut Option<Recovery>,
    runtime_provision: &mut Option<Provision>,
    paused_notice: &mut Option<String>,
) {
    *failed_provision = None;
    *unpublished_recovery = None;
    *unpublished_recovery_attempted = false;
    *home_recovery = None;
    *runtime_provision = None;
    *paused_notice = None;
}

/// Select the original lease only for a numbered Sandbox operation.
#[cfg_attr(verus_keep_ghost, verus_spec(numbered => ensures numbered_lease_selection_rule(lease, numbered)))]
pub fn lifecycle_numbered_lease(lease: Option<&ActiveOpLease>) -> Option<&ActiveOpLease> {
    match lease {
        Some(lease)
            if matches!(
                lease.observe().kind,
                MajorOpKind::PauseSandbox
                    | MajorOpKind::ReviveSandbox
                    | MajorOpKind::UpdateSandboxImage
            ) =>
        {
            Some(lease)
        }
        _ => None,
    }
}

/// These three in-progress lifecycle states require a numbered operation.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures numbered_lease_requirement_rule(status, required)))]
pub fn lifecycle_requires_numbered_lease(status: SandboxStatus) -> bool {
    matches!(
        status,
        SandboxStatus::Pausing | SandboxStatus::Reviving | SandboxStatus::Rotating
    )
}

/// The attempted flag can persist only with a numbered image update.
#[cfg_attr(verus_keep_ghost, verus_spec(invalid => ensures recovery_attempt_owner_rule(attempted, kind, invalid)))]
pub fn recovery_attempt_is_unowned(attempted: bool, kind: Option<MajorOpKind>) -> bool {
    attempted && !matches!(kind, Some(MajorOpKind::UpdateSandboxImage))
}

/// A recorded failed update is incompatible with a Rotating Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(invalid =>
    requires lifecycle_status_defined(failed_at is Some, status),
    ensures failed_update_lifecycle_rule(failed_at, status, invalid),
))]
pub fn failed_update_is_invalid(
    failed_at: Option<&str>,
    status: impl FnOnce() -> SandboxStatus,
) -> bool {
    failed_at.is_some() && matches!(status(), SandboxStatus::Rotating)
}

/// Require a reserved authority and a parseable completion time when recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(invalid => ensures lifecycle_authority_rule(next_authority, completed, invalid)))]
pub fn lifecycle_authority_is_invalid(next_authority: u64, completed: Option<&str>) -> bool {
    if next_authority == 0 {
        return true;
    }
    match completed {
        None => false,
        Some(stamp) => seconds_from_rfc3339(stamp).is_none(),
    }
}

/// A recorded pause notice belongs only to the pause, revive or rotation states.
#[cfg_attr(verus_keep_ghost, verus_spec(invalid =>
    requires lifecycle_status_defined(notice is Some, status),
    ensures paused_notice_status_rule(notice, status, invalid),
))]
pub fn paused_notice_status_is_invalid(
    notice: Option<&str>,
    status: impl FnOnce() -> SandboxStatus,
) -> bool {
    notice.is_some()
        && !matches!(
            status(),
            SandboxStatus::Pausing
                | SandboxStatus::Paused
                | SandboxStatus::Reviving
                | SandboxStatus::Rotating
        )
}

/// A paused Sandbox must retain a complete checkpoint or Home recovery evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures paused_evidence_rule(status, has_checkpoint, has_recovery, missing)))]
pub fn paused_evidence_is_missing(
    status: SandboxStatus,
    has_checkpoint: bool,
    has_recovery: bool,
) -> bool {
    matches!(status, SandboxStatus::Paused) && !has_checkpoint && !has_recovery
}

/// Admit retained recovery for a numbered operation or a paused Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(invalid =>
    requires lifecycle_status_defined(numbered is None, status),
    ensures home_recovery_context_rule(
        numbered, interrupted, unpublished, attempted, resume_pause, status, invalid,
    ),
))]
pub fn home_recovery_context_is_invalid(
    numbered: Option<MajorOpKind>,
    interrupted: bool,
    unpublished: bool,
    attempted: bool,
    resume_pause: bool,
    status: impl FnOnce() -> SandboxStatus,
) -> bool {
    let operation_allows_home = numbered.is_some() || matches!(status(), SandboxStatus::Paused);
    let interrupted_pause = match numbered {
        Some(MajorOpKind::ReviveSandbox) => interrupted,
        Some(MajorOpKind::UpdateSandboxImage) => unpublished || attempted,
        _ => false,
    };
    !operation_allows_home || (resume_pause && !interrupted_pause)
}

/// Admit release at retirement or after failure with no remaining runtime, receipt or native pool.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires released_home_observations_defined(first, status, runtime_absent),
    ensures released_home_rule(first, has_receipt, has_native_pool, status, runtime_absent, allowed),
))]
pub fn released_home_is_allowed(
    first: SandboxStatus,
    has_receipt: bool,
    has_native_pool: bool,
    status: impl FnOnce() -> SandboxStatus,
    runtime_absent: impl FnOnce() -> bool,
) -> bool {
    matches!(first, SandboxStatus::Retiring | SandboxStatus::Retired)
        || (matches!(status(), SandboxStatus::Failed)
            && runtime_absent()
            && !has_receipt
            && !has_native_pool)
}

/// A bound runtime needs an attachment. Release and retirement must agree with retained custody.
#[cfg_attr(verus_keep_ghost, verus_spec(invalid =>
    requires home_custody_observations_defined(has_runtime, released, released_allowed, attachment_absent, status),
    ensures retained_home_custody_rule(has_runtime, released, released_allowed, attachment_absent, status, invalid),
))]
pub fn retained_home_custody_is_invalid(
    has_runtime: bool,
    released: bool,
    released_allowed: bool,
    attachment_absent: impl FnOnce() -> bool,
    status: impl FnOnce() -> SandboxStatus,
) -> bool {
    (has_runtime && attachment_absent())
        || (released && !released_allowed)
        || (matches!(status(), SandboxStatus::Retired) && !released)
}

/// Run retained validation ports in the stored lifecycle's refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires lifecycle_sources_defined(restore, archive, image_origin, custom, suspended),
    ensures lifecycle_source_validation_rule(restore, archive, image_origin, custom, suspended, result),
))]
pub fn validate_lifecycle_sources(
    restore: impl FnOnce() -> Result<(), SandboxModelError>,
    archive: impl FnOnce() -> Result<(), SandboxModelError>,
    image_origin: impl FnOnce() -> Result<(), SandboxModelError>,
    custom: impl FnOnce() -> Result<(), SandboxModelError>,
    suspended: impl FnOnce() -> Result<(), SandboxModelError>,
) -> Result<(), SandboxModelError> {
    restore()?;
    archive()?;
    image_origin()?;
    custom()?;
    suspended()
}

/// Check retained recovery records before assigning an attempted recovery to a numbered update.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recovery_checks_defined(failed, validate_failed, unpublished, validate_unpublished),
    ensures retained_recovery_checks_rule(failed, validate_failed, unpublished, validate_unpublished, attempted, kind, result),
))]
pub fn validate_retained_recovery_checks<'a, Failed, Unpublished>(
    failed: Option<&'a Failed>,
    validate_failed: impl FnOnce(&'a Failed) -> Result<(), SandboxModelError>,
    unpublished: Option<&'a Unpublished>,
    validate_unpublished: impl FnOnce(&'a Unpublished) -> Result<(), SandboxModelError>,
    attempted: bool,
    kind: Option<MajorOpKind>,
) -> Result<(), SandboxModelError> {
    if let Some(failed) = failed {
        validate_failed(failed)?;
    }
    if let Some(unpublished) = unpublished {
        validate_unpublished(unpublished)?;
    }
    if recovery_attempt_is_unowned(attempted, kind) {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle",
        });
    }
    Ok(())
}

/// The original update request and its optional retained transition.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedUpdateRequest<'a, Request, Transition> {
    pub request: &'a Request,
    pub failed_at: Option<&'a str>,
    pub transition: Option<&'a Transition>,
}

/// Check the update record, its failure status and its retained transition in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires retained_update_inputs_defined(update, validate_update, request, status, validate_transition),
    ensures retained_update_order_rule(update, validate_update, request, status, validate_transition, result),
))]
pub fn validate_retained_update<'a, Update, Request, Transition>(
    update: &'a Update,
    validate_update: impl FnOnce(&'a Update) -> Result<(), SandboxModelError>,
    request: Option<RetainedUpdateRequest<'a, Request, Transition>>,
    status: impl FnOnce() -> SandboxStatus,
    validate_transition: impl FnOnce(&'a Transition, &'a Request) -> Result<(), SandboxModelError>,
) -> Result<(), SandboxModelError> {
    validate_update(update)?;
    if let Some(request) = request {
        if failed_update_is_invalid(request.failed_at, status) {
            return Err(SandboxModelError::InvalidValue {
                field: "sandbox.lifecycle",
            });
        }
        if let Some(transition) = request.transition {
            validate_transition(transition, request.request)?;
        }
    }
    Ok(())
}

/// Return the first error from the retained interruption, checkpoint or Home recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires lifecycle_retained_records_defined(interruption, validate_interruption, checkpoint, validate_checkpoint, home, validate_home),
    ensures lifecycle_retained_records_rule(interruption, validate_interruption, checkpoint, validate_checkpoint, home, validate_home, result),
))]
pub fn validate_lifecycle_retained_records<'a, Interruption, Checkpoint, Home>(
    interruption: Option<&'a Interruption>,
    validate_interruption: impl FnOnce(&'a Interruption) -> Result<(), SandboxModelError>,
    checkpoint: Option<&'a Checkpoint>,
    validate_checkpoint: impl FnOnce(&'a Checkpoint) -> Result<(), SandboxModelError>,
    home: Option<&'a Home>,
    validate_home: impl FnOnce(&'a Home) -> Result<(), SandboxModelError>,
) -> Result<(), SandboxModelError> {
    if let Some(interruption) = interruption {
        validate_interruption(interruption)?;
    }
    if let Some(checkpoint) = checkpoint {
        validate_checkpoint(checkpoint)?;
    }
    if let Some(home) = home {
        validate_home(home)?;
    }
    Ok(())
}

/// Stored authority, pause notice and evidence used after the Home checks.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleValidationTail<'a> {
    pub next_authority: u64,
    pub completed_at: Option<&'a str>,
    pub notice: Option<&'a str>,
    pub has_checkpoint: bool,
    pub has_recovery: bool,
}

/// Return the first retained Home, authority, checkpoint, rotation or pause refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires lifecycle_validation_tail_defined(home, validate_home, &stored, validate_checkpoints, validate_rotation, notice_status, evidence_status),
    ensures lifecycle_validation_tail_rule(home, validate_home, &stored, validate_checkpoints, validate_rotation, notice_status, evidence_status, result),
))]
pub fn validate_lifecycle_tail<'a, Home>(
    home: Option<&'a Home>,
    validate_home: impl FnOnce(&'a Home) -> Result<(), SandboxModelError>,
    stored: LifecycleValidationTail<'_>,
    validate_checkpoints: impl FnOnce() -> Result<(), SandboxModelError>,
    validate_rotation: impl FnOnce() -> Result<(), SandboxModelError>,
    notice_status: impl FnOnce() -> SandboxStatus,
    evidence_status: impl FnOnce() -> SandboxStatus,
) -> Result<(), SandboxModelError> {
    if let Some(home) = home {
        validate_home(home)?;
    }
    if lifecycle_authority_is_invalid(stored.next_authority, stored.completed_at) {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle",
        });
    }
    validate_checkpoints()?;
    validate_rotation()?;
    if paused_notice_is_invalid(stored.notice) {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle",
        });
    }
    if paused_notice_status_is_invalid(stored.notice, notice_status) {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle",
        });
    }
    if paused_evidence_is_missing(
        evidence_status(),
        stored.has_checkpoint,
        stored.has_recovery,
    ) {
        return Err(SandboxModelError::InvalidValue {
            field: "sandbox.lifecycle",
        });
    }
    Ok(())
}

/// Validate the original numbered lease and each retained lifecycle group in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires lifecycle_validation_order_defined(status, numbered, check_numbered, sources, recovery, update, validate_update, retained, tail),
    ensures lifecycle_validation_order_rule(status, numbered, check_numbered, sources, recovery, update, validate_update, retained, tail, result),
))]
pub fn validate_lifecycle_order<'a, Update>(
    status: SandboxStatus,
    numbered: Option<&'a ActiveOpLease>,
    check_numbered: impl FnOnce(&'a ActiveOpLease) -> Result<(), SandboxModelError>,
    sources: impl FnOnce() -> Result<(), SandboxModelError>,
    recovery: impl FnOnce() -> Result<(), SandboxModelError>,
    update: Option<&'a Update>,
    validate_update: impl FnOnce(&'a Update) -> Result<(), SandboxModelError>,
    retained: impl FnOnce() -> Result<(), SandboxModelError>,
    tail: impl FnOnce() -> Result<(), SandboxModelError>,
) -> Result<(), SandboxModelError> {
    if lifecycle_requires_numbered_lease(status) {
        let Some(lease) = numbered else {
            return Err(SandboxModelError::InvalidValue {
                field: "sandbox.lifecycle",
            });
        };
        check_numbered(lease)?;
    }
    sources()?;
    recovery()?;
    if let Some(update) = update {
        validate_update(update)?;
    }
    retained()?;
    tail()
}

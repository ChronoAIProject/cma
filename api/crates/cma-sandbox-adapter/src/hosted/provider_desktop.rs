//! Hold the original pending desktop challenge and check its immutable authority.
use super::provider_desktop_policy::{
    desktop_challenge_duration, desktop_pending_matches, desktop_same_session, DesktopSessionRef,
};
use cma_runtime_wire::{
    desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge},
    runtime::RuntimeHandle,
    runtime_failure::WireValueError,
};
use std::time::Duration;
use tokio::time::Instant;

pub struct Pending<Captured> {
    pub captured: Captured,
    pub challenge: DesktopOwnershipChallenge,
    pub deadline: Instant,
}

// formal: no decision — Borrow the original durable desktop claim coordinates.
pub fn session(owner: &DesktopOwnership) -> DesktopSessionRef<'_> {
    DesktopSessionRef {
        sandbox: &owner.sandbox_id,
        runtime: &owner.runtime_id,
        session: &owner.session_id,
        boot: owner.boot_id.as_deref(),
        epoch: owner.epoch,
    }
}

// formal: core — Compare the original desktop claim coordinates. | hosted_provider_desktop_policy::desktop_same_session
pub fn same_session(left: &DesktopOwnership, right: &DesktopOwnership) -> bool {
    desktop_same_session(session(left), session(right))
}

// formal: blocked — Observe the actual original pending challenge and immutable receiver identity. | Wire desktop claim projection | Apply the exact challenge and receiver rule before an ownership confirmation. | provider_desktop::actual_pending_and_renewal_keep_original_authority
pub fn pending_matches(
    held: &DesktopOwnershipChallenge,
    captured: &RuntimeHandle,
    captured_sandbox: Option<&str>,
    handle: &RuntimeHandle,
    owner: &DesktopOwnership,
    offered: &DesktopOwnershipChallenge,
) -> bool {
    desktop_pending_matches(
        (&held.nonce, held.valid_for_ms),
        (&offered.nonce, offered.valid_for_ms),
        handle.as_str(),
        captured.as_str(),
        &owner.runtime_id,
        captured_sandbox,
        &owner.sandbox_id,
    )
}

pub enum DeadlineRefusal {
    Invalid(WireValueError),
    ExpiredOrWrongDuration,
}

// formal: blocked — Derive the original monotonic challenge deadline. | Wire challenge validation and Tokio clock | Apply desktop_challenge_duration after Wire validation and refuse the actual expired deadline. | provider_desktop::actual_pending_and_renewal_keep_original_authority
pub fn challenge_deadline(
    started: Instant,
    challenge: &DesktopOwnershipChallenge,
) -> Result<Instant, DeadlineRefusal> {
    challenge.validate().map_err(DeadlineRefusal::Invalid)?;
    if !desktop_challenge_duration(challenge.valid_for_ms) {
        return Err(DeadlineRefusal::ExpiredOrWrongDuration);
    }
    let until = started + Duration::from_millis(challenge.valid_for_ms);
    if until <= Instant::now() {
        return Err(DeadlineRefusal::ExpiredOrWrongDuration);
    }
    Ok(until)
}

//! Ordered challenge, lease and floor publication effects.

use crate::desktop_admission::{
    desktop_challenge_target, desktop_deadline_current, desktop_live_floor, same_desktop_session,
    DesktopReceiverIdentity, DesktopSession,
};
use crate::desktop_admission_plan::{desktop_takeover_write, DesktopTakeover, DesktopTakeoverWrite};
use crate::desktop_custody::{desktop_observe_custody, DESKTOP_FLOOR_MARKER};
use crate::desktop_floor_observation::{confirm_reservation, ConfirmMode};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("confirmation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures confirmation_challenge_rule(remaining, sandbox, runtime, owner, current)))]
pub fn confirmation_challenge(
    remaining: Option<u128>,
    sandbox: &str,
    runtime: &str,
    owner: DesktopSession<'_>,
) -> bool {
    desktop_deadline_current(remaining) && desktop_challenge_target(sandbox, runtime, owner)
}

#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures confirmation_live_rule(poisoned, remaining, retained, receiver, owner, live)))]
pub fn confirmation_live(
    poisoned: bool,
    remaining: Option<u128>,
    retained: Option<(DesktopReceiverIdentity<'_>, DesktopSession<'_>, bool)>,
    receiver: DesktopReceiverIdentity<'_>,
    owner: DesktopSession<'_>,
) -> bool {
    desktop_observe_custody(poisoned)
        && desktop_deadline_current(remaining)
        && desktop_live_floor(retained, receiver, owner)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures confirmation_renewal_prior_rule(previous, offered, allowed)))]
pub fn confirmation_renewal_prior(
    previous: DesktopSession<'_>,
    offered: DesktopSession<'_>,
) -> bool {
    same_desktop_session(previous, offered)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmationFenceEffect {
    ClearDeadline,
    SetRevision(u64),
    ClearChallenges,
    Notify,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmationFencePlan {
    Refuse,
    ClearAndRefuse(ConfirmationFenceEffect),
    Advance([ConfirmationFenceEffect; 4]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures confirmation_takeover_effects_rule(observed, effects)))]
pub fn confirmation_takeover_effects(observed: DesktopTakeover) -> ConfirmationFencePlan {
    match observed {
        DesktopTakeover::Stale => ConfirmationFencePlan::Refuse,
        DesktopTakeover::ClearDeadlineAndRefuse => {
            ConfirmationFencePlan::ClearAndRefuse(ConfirmationFenceEffect::ClearDeadline)
        }
        DesktopTakeover::Advance(revision) => ConfirmationFencePlan::Advance([
            ConfirmationFenceEffect::ClearDeadline,
            ConfirmationFenceEffect::SetRevision(revision),
            ConfirmationFenceEffect::ClearChallenges,
            ConfirmationFenceEffect::Notify,
        ]),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ConfirmationRecord<R, O> {
    pub version: u32,
    pub receiver: R,
    pub owner: O,
    pub retired: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures confirmation_tombstone_rule(pending, receiver, owner, record)))]
pub fn confirmation_tombstone<R, O>(
    pending: bool,
    receiver: R,
    owner: O,
) -> Option<ConfirmationRecord<R, O>> {
    if matches!(desktop_takeover_write(!pending), DesktopTakeoverWrite::TombstoneBeforeDrain) {
        Some(ConfirmationRecord {
            version: 1,
            receiver,
            owner,
            retired: true,
        })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures confirmation_record_rule(receiver, owner, record)))]
pub fn confirmation_record<R, O>(receiver: R, owner: O) -> ConfirmationRecord<R, O> {
    ConfirmationRecord {
        version: 1,
        receiver,
        owner,
        retired: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures confirmation_install_rule(mode, deadline, reserved, update)))]
pub fn confirmation_install<T>(
    mode: ConfirmMode,
    deadline: T,
    reserved: bool,
) -> (Option<T>, bool) {
    (Some(deadline), confirm_reservation(mode, reserved))
}

#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures confirmation_expiry_rule(challenge, prior, mode, ended)))]
pub fn confirmation_expiry(
    challenge: Option<u128>,
    prior: Option<u128>,
    mode: ConfirmMode,
) -> bool {
    !desktop_deadline_current(challenge)
        || (matches!(mode, ConfirmMode::Renewal) && !desktop_deadline_current(prior))
}

#[cfg_attr(verus_keep_ghost, verus_spec(receipt => ensures confirmation_challenge_receipt_rule(nonce, valid_for, receipt)))]
pub fn confirmation_challenge_receipt<T>(nonce: T, valid_for: u64) -> (T, u64) {
    (nonce, valid_for)
}

#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures confirmation_prior_lease_rule(window, present)))]
pub fn confirmation_prior_lease<T>(window: &Option<T>) -> bool {
    window.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FloorMarkerEffect<'a, P> {
    Write { path: P, bytes: &'a [u8] },
    SyncParent(P),
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures confirmation_marker_effects_rule(path, effects)))]
pub fn confirmation_marker_effects<P: Copy>(path: P) -> [FloorMarkerEffect<'static, P>; 2] {
    [
        FloorMarkerEffect::Write {
            path,
            bytes: DESKTOP_FLOOR_MARKER,
        },
        FloorMarkerEffect::SyncParent(path),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FloorSaveEffect<'a, P> {
    Write(&'a [u8]),
    SyncFile,
    Rename { from: P, to: P },
}

#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures confirmation_floor_effects_rule(bytes, temporary, target, effects)))]
pub fn confirmation_floor_effects<P>(
    bytes: &[u8],
    temporary: P,
    target: P,
) -> [FloorSaveEffect<'_, P>; 3] {
    [
        FloorSaveEffect::Write(bytes),
        FloorSaveEffect::SyncFile,
        FloorSaveEffect::Rename {
            from: temporary,
            to: target,
        },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(paths => ensures confirmation_floor_paths_rule(paths)))]
pub fn confirmation_floor_paths() -> (&'static str, &'static str) {
    ("activated", "floor.json")
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures confirmation_prior_clock_rule(challenge, mode, next)))]
pub fn confirmation_prior_clock(challenge: Option<u128>, mode: ConfirmMode) -> bool {
    desktop_deadline_current(challenge) && matches!(mode, ConfirmMode::Renewal)
}

#[allow(clippy::result_unit_err)]
#[cfg_attr(verus_keep_ghost, verus_spec(challenge => ensures confirmation_removed_nonce_rule(observed, challenge)))]
pub fn confirmation_removed_nonce<T>(observed: Option<T>) -> Result<T, ()> {
    match observed {
        Some(challenge) => Ok(challenge),
        None => Err(()),
    }
}

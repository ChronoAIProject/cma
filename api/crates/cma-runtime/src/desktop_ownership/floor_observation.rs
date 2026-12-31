//! Desktop floor updates and session registration from receiver observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("floor_observation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FloorMetadata {
    Found { directory: bool, symlink: bool },
    Error(u32),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FloorLoadStep {
    ReadMarker,
    CheckLegacyMarker,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures floor_load_step_rule(observed, not_found, step)))]
pub fn floor_load_step(observed: FloorMetadata, not_found: u32) -> FloorLoadStep {
    match observed {
        FloorMetadata::Found { directory, symlink }
            if crate::desktop_custody::desktop_floor_namespace(directory, symlink) =>
        {
            FloorLoadStep::ReadMarker
        }
        FloorMetadata::Error(kind) if kind == not_found => FloorLoadStep::CheckLegacyMarker,
        _ => FloorLoadStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(legacy => ensures absent_floor_legacy_rule(observed, not_found, legacy)))]
pub fn absent_floor_legacy(observed: FloorMetadata, not_found: u32) -> bool {
    match observed {
        FloorMetadata::Error(kind) => kind == not_found,
        FloorMetadata::Found { .. } => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FloorMarkerStep {
    Read,
    WriteAndSyncParent,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures floor_marker_step_rule(observed, not_found, step)))]
pub fn floor_marker_step(observed: FloorMetadata, not_found: u32) -> FloorMarkerStep {
    match observed {
        FloorMetadata::Found { .. } => FloorMarkerStep::Read,
        FloorMetadata::Error(kind) if kind == not_found => FloorMarkerStep::WriteAndSyncParent,
        FloorMetadata::Error(_) => FloorMarkerStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FloorPublication<T, E> {
    Keep,
    RemovePending(T, E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures floor_publish_outcome_rule(result, temporary, step)))]
pub fn floor_publish_outcome<T, E>(result: Result<(), E>, temporary: T) -> FloorPublication<T, E> {
    match result {
        Ok(()) => FloorPublication::Keep,
        Err(error) => FloorPublication::RemovePending(temporary, error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FloorStateAfterWrite<T> {
    Commit { record: T, legacy_closed: bool },
    Poison,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures floor_state_after_write_rule(result, record, next)))]
pub fn floor_state_after_write<T, E>(result: Result<(), E>, record: T) -> FloorStateAfterWrite<T> {
    match result {
        Ok(()) => FloorStateAfterWrite::Commit { record, legacy_closed: true },
        Err(_) => FloorStateAfterWrite::Poison,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PoisonFloor<D> {
    pub poisoned: bool,
    pub legacy_closed: bool,
    pub deadline: Option<D>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures poison_floor_state_rule(plan)))]
pub fn poison_floor_state<D>() -> PoisonFloor<D> {
    PoisonFloor { poisoned: true, legacy_closed: true, deadline: None }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures desktop_registration_owner_rule(offered, allowed)))]
pub fn desktop_registration_owner<T>(offered: Option<T>) -> Result<T, ()> {
    match offered {
        Some(owner) => Ok(owner),
        None => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopControlEvent<T> {
    Deadline,
    StateChanged,
    Operation(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopControlStep<T> {
    Refuse,
    ObserveAgain,
    ConfirmAndReturn(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_control_event_rule(event, step)))]
pub fn desktop_control_event<T>(event: DesktopControlEvent<T>) -> DesktopControlStep<T> {
    match event {
        DesktopControlEvent::Deadline => DesktopControlStep::Refuse,
        DesktopControlEvent::StateChanged => DesktopControlStep::ObserveAgain,
        DesktopControlEvent::Operation(value) => DesktopControlStep::ConfirmAndReturn(value),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ConfirmMode {
    Fresh,
    Renewal,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmDeadlineStep {
    Refuse,
    Continue,
    CheckPriorLease,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures confirm_deadline_step_rule(challenge_ns, mode, step)))]
pub fn confirm_deadline_step(challenge_ns: Option<u128>, mode: ConfirmMode) -> ConfirmDeadlineStep {
    if !crate::desktop_admission::desktop_deadline_current(challenge_ns) {
        return ConfirmDeadlineStep::Refuse;
    }
    match mode {
        ConfirmMode::Fresh => ConfirmDeadlineStep::Continue,
        ConfirmMode::Renewal => ConfirmDeadlineStep::CheckPriorLease,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(drains => ensures confirm_drain_prior_rule(mode, drains)))]
pub fn confirm_drain_prior(mode: ConfirmMode) -> bool {
    match mode {
        ConfirmMode::Fresh => true,
        ConfirmMode::Renewal => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(retain => ensures confirm_reservation_rule(mode, reserved, retain)))]
pub fn confirm_reservation(mode: ConfirmMode, reserved: bool) -> bool {
    match mode {
        ConfirmMode::Fresh => false,
        ConfirmMode::Renewal => reserved,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopRegistration<T> {
    Reserve { owner: T, revision: u64 },
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_registration_rule(owner, revision, reserved, step)))]
pub fn desktop_registration<T>(owner: Option<T>, revision: u64, reserved: bool) -> DesktopRegistration<T> {
    if reserved {
        return DesktopRegistration::Refuse;
    }
    match owner {
        Some(owner) => DesktopRegistration::Reserve { owner, revision },
        None => DesktopRegistration::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures desktop_owned_completion_rule(owner, registered, revision, active)))]
pub fn desktop_owned_completion<T>(owner: Option<T>, registered: u64, revision: u64) -> bool {
    owner.is_some() && crate::desktop_custody::desktop_finish_revision(revision, registered)
}

#[cfg_attr(verus_keep_ghost, verus_spec(file => ensures desktop_floor_file_rule(opened, regular, file)))]
pub fn desktop_floor_file<T>(opened: T, regular: bool) -> Option<T> {
    if regular { Some(opened) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopPendingFloor<P, F> {
    Use(P, F),
    Retry,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_pending_floor_rule(created, path, occupied, step)))]
pub fn desktop_pending_floor<P, F>(
    created: Result<F, u32>, path: P, occupied: u32,
) -> DesktopPendingFloor<P, F> {
    use crate::desktop_custody::{desktop_floor_create, FloorCreateObservation, FloorCreateStep};
    let observation = match created {
        Ok(file) => FloorCreateObservation::Created(file),
        Err(kind) if kind == occupied => FloorCreateObservation::Occupied,
        Err(_) => FloorCreateObservation::Unavailable,
    };
    match desktop_floor_create(observation) {
        FloorCreateStep::Use(file) => DesktopPendingFloor::Use(path, file),
        FloorCreateStep::Retry => DesktopPendingFloor::Retry,
        FloorCreateStep::Refuse => DesktopPendingFloor::Refuse,
    }
}

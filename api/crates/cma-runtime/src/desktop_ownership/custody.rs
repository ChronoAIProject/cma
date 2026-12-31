//! The desktop receiver's durable floor and its local session fences.

use crate::desktop_admission::{
    desktop_owner_scope, same_desktop_receiver, same_desktop_session, DesktopReceiverIdentity,
    DesktopSession,
};
use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DESKTOP_FLOOR_MARKER: &[u8; 21] = b"cma-desktop-owner-v1\n";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DESKTOP_FLOOR_BYTES: u64 = 8192;
pub const DESKTOP_FLOOR_READ_BYTES: u64 = DESKTOP_FLOOR_BYTES + 1;
pub const DESKTOP_FLOOR_ATTEMPTS: u32 = 16;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DesktopFloor<'a> {
    pub format: u32,
    pub receiver: DesktopReceiverIdentity<'a>,
    pub owner: DesktopSession<'a>,
    pub issued_ms: i64,
    pub expires_ms: i64,
    pub retired: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct InitialDesktopFloor<T> {
    pub record: Option<T>,
    pub poisoned: bool,
    pub legacy_closed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(initial => ensures desktop_initial_custody_rule(loaded, initial)))]
pub fn desktop_initial_custody<T>(loaded: Result<Option<T>, ()>) -> InitialDesktopFloor<T> {
    match loaded {
        Ok(record) => InitialDesktopFloor {
            legacy_closed: record.is_some(),
            record,
            poisoned: false,
        },
        Err(()) => InitialDesktopFloor {
            record: None,
            poisoned: true,
            legacy_closed: true,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures desktop_floor_equality_rule(left, right, equal)))]
pub fn desktop_floor_equal(left: DesktopFloor<'_>, right: DesktopFloor<'_>) -> bool {
    left.format == right.format
        && same_desktop_receiver(left.receiver, right.receiver)
        && same_desktop_session(left.owner, right.owner)
        && left.issued_ms == right.issued_ms
        && left.expires_ms == right.expires_ms
        && left.retired == right.retired
}

#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures desktop_retained_custody_rule(memory, disk, held)))]
pub fn desktop_retained_custody(
    memory: Option<DesktopFloor<'_>>,
    disk: Result<Option<DesktopFloor<'_>>, ()>,
) -> bool {
    match (memory, disk) {
        (None, Ok(None)) => true,
        (Some(memory), Ok(Some(disk))) => desktop_floor_equal(memory, disk),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures desktop_floor_write_rule(current, requested, needed)))]
pub fn desktop_floor_write_required(
    current: Option<DesktopFloor<'_>>,
    requested: DesktopFloor<'_>,
) -> bool {
    match current {
        None => true,
        Some(current) => !desktop_floor_equal(current, requested),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures desktop_floor_namespace_rule(directory, linked, valid)))]
pub fn desktop_floor_namespace(directory: bool, linked: bool) -> bool {
    directory && !linked
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures desktop_floor_marker_rule(read, valid)))]
pub fn desktop_floor_marker_matches(read: &[u8]) -> bool {
    exact_bytes(read, DESKTOP_FLOOR_MARKER)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures desktop_floor_format_rule(version, valid)))]
pub fn desktop_floor_format(version: u32) -> bool {
    version == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures desktop_floor_owner_rule(receiver, owner, valid)))]
pub fn desktop_floor_owner(
    receiver: DesktopReceiverIdentity<'_>,
    owner: DesktopSession<'_>,
) -> bool {
    desktop_owner_scope(owner, receiver) && receiver.generation != 0 && !receiver.boot.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures desktop_floor_size_rule(bytes, valid)))]
pub fn desktop_floor_size(bytes: u64) -> bool {
    bytes <= DESKTOP_FLOOR_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FloorCreateObservation<T> {
    Created(T),
    Occupied,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FloorCreateStep<T> {
    Use(T),
    Retry,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_floor_create_rule(result, step)))]
pub fn desktop_floor_create<T>(result: FloorCreateObservation<T>) -> FloorCreateStep<T> {
    match result {
        FloorCreateObservation::Created(file) => FloorCreateStep::Use(file),
        FloorCreateObservation::Occupied => FloorCreateStep::Retry,
        FloorCreateObservation::Unavailable => FloorCreateStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopSessionStep<T> {
    Refuse,
    Legacy,
    CheckOwner(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures desktop_session_step_rule(poisoned, current, registered, legacy_closed, owner, step)))]
pub fn desktop_session_step<T>(
    poisoned: bool,
    current: u64,
    registered: u64,
    legacy_closed: bool,
    owner: Option<T>,
) -> DesktopSessionStep<T> {
    if poisoned || current != registered {
        return DesktopSessionStep::Refuse;
    }
    match owner {
        Some(owner) => DesktopSessionStep::CheckOwner(owner),
        None if !legacy_closed => DesktopSessionStep::Legacy,
        None => DesktopSessionStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures desktop_finish_revision_rule(current_revision, completed_revision, current)))]
pub fn desktop_finish_revision(current_revision: u64, completed_revision: u64) -> bool {
    current_revision == completed_revision
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures desktop_next_revision_rule(current, next)))]
pub fn desktop_next_revision(current: u64) -> Option<u64> {
    current.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures desktop_retire_floor_rule(record, plan)))]
pub fn desktop_retire_floor<T>(record: Option<T>) -> Option<(T, bool)> {
    match record {
        Some(record) => Some((record, true)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(observe => ensures desktop_observe_custody_rule(poisoned, observe)))]
pub fn desktop_observe_custody(poisoned: bool) -> bool {
    !poisoned
}

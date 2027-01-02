//! Identity and retry cursor rules for stored Sandbox events.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("event_rules_spec.rs");

/// What one Sandbox event says about its credential, with the key generation it names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialEvent {
    Changed(u64),
    RenewalApprovalRequired(u64),
    Other,
}

/// The renewal marker column by its BSON type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerCell {
    Missing,
    Boolean(bool),
    Other,
}

/// The renewal marker as it is stored beside an event record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewalMarker {
    Missing,
    Set,
    Invalid,
}

/// How a stored event continues after its renewal marker was read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredRenewal {
    Original,
    ApprovalRequired(u64),
    WrongEvent,
    WrongMarker,
}

/// Rule — Store only a renewal notice as a credential change with its marker, and keep its key generation.
#[cfg_attr(verus_keep_ghost, verus_spec(notice => ensures renewal_notice_rule(event, notice)))]
pub fn renewal_notice(event: CredentialEvent) -> Option<u64> {
    match event {
        CredentialEvent::RenewalApprovalRequired(generation) => Some(generation),
        CredentialEvent::Changed(_) | CredentialEvent::Other => None,
    }
}

/// Rule — Only the Boolean true sets the marker. The Boolean false and every other type are invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(marker => ensures renewal_marker_rule(cell, marker)))]
pub fn marker_of(cell: MarkerCell) -> RenewalMarker {
    match cell {
        MarkerCell::Missing => RenewalMarker::Missing,
        MarkerCell::Boolean(true) => RenewalMarker::Set,
        MarkerCell::Boolean(false) | MarkerCell::Other => RenewalMarker::Invalid,
    }
}

/// Rule — Read a marked credential change as a renewal notice, refuse a marker beside any other event first and then every other marker value.
#[cfg_attr(verus_keep_ghost, verus_spec(renewal => ensures stored_renewal_rule(marker, event, renewal)))]
pub fn stored_renewal(marker: RenewalMarker, event: CredentialEvent) -> StoredRenewal {
    match (marker, event) {
        (RenewalMarker::Missing, _) => StoredRenewal::Original,
        (RenewalMarker::Set, CredentialEvent::Changed(generation)) => {
            StoredRenewal::ApprovalRequired(generation)
        }
        (RenewalMarker::Invalid, CredentialEvent::Changed(_)) => StoredRenewal::WrongMarker,
        _ => StoredRenewal::WrongEvent,
    }
}

/// Rule — Require the two stored event identifiers and signed sequence to agree with the decoded event.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures sandbox_event_identity_rule(row, event, valid)))]
pub fn sandbox_event_identity_matches(
    row: (Option<&str>, Option<&str>, Option<i64>),
    event: (&str, &str, i64),
) -> bool {
    match row {
        (Some(id), Some(sandbox), Some(sequence)) => {
            id == event.0 && sandbox == event.1 && sequence == event.2
        }
        _ => false,
    }
}

/// Rule — Use the last recorded progress sequence when it exists and zero before any progress.
#[cfg_attr(verus_keep_ghost, verus_spec(cursor => ensures sandbox_retry_cursor_rule(latest_progress, cursor)))]
pub fn sandbox_retry_cursor(latest_progress: Option<u64>) -> u64 {
    match latest_progress {
        Some(sequence) => sequence,
        None => 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SnapshotEventConflict;

/// Confirm the exact retained event or report a conflicting sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires snapshot_event_answers(stored, expected, same_event),
    ensures snapshot_event_confirmation_rule(stored, expected, same_event, result)
))]
pub fn confirm_snapshot_event<T>(
    stored: Option<T>,
    expected: &T,
    same_event: impl FnOnce(&T, &T) -> bool,
) -> Result<Option<T>, SnapshotEventConflict> {
    match stored {
        Some(actual) if same_event(&actual, expected) => Ok(Some(actual)),
        Some(_) => Err(SnapshotEventConflict),
        None => Ok(None),
    }
}

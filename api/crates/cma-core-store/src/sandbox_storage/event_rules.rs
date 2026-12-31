//! Identity and retry cursor rules for stored Sandbox events.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("event_rules_spec.rs");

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
    requires stored matches Some(actual) ==> same_event.requires((&actual, expected)),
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

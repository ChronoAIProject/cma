//! Decide whether a retained row can conclusively skip inactivity admission.

use cma_sandbox_domain::{pause::InactivityPauseCause, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PauseStatus {
    Active,
    Pausing,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DesktopFence {
    Absent,
    Integer(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseSnapshot<'a> {
    pub sandbox_id: &'a str,
    pub status: PauseStatus,
    pub always_on: Option<bool>,
    pub last_seq: Option<i64>,
    pub desktop_fence: DesktopFence,
}

/// A policy revision pins the settings check to the existing transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures unpinned_pause_rule(revision, check)))]
pub fn unpinned_pause(revision: Option<u64>) -> bool {
    revision.is_none()
}

/// Select the exact Sandbox lookup only when admission has no pinned revision.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures pause_lookup_rule(revision, requested, query)))]
pub fn pause_lookup(revision: Option<u64>, requested: &str) -> Option<(&'static str, &str)> {
    if unpinned_pause(revision) {
        Some(("_id", requested))
    } else {
        None
    }
}

/// Driver errors and absent records both leave the transaction to decide.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures pause_read_row_rule(observed, row)))]
pub fn pause_read_row<T, E>(observed: Result<Option<T>, E>) -> Option<T> {
    match observed {
        Ok(row) => row,
        Err(_) => None,
    }
}

/// Decode the same retained record only for an unpinned request.
#[cfg_attr(verus_keep_ghost, verus_spec(row =>
    requires revision.is_none() ==> decode.requires((document,)),
    ensures decode_pause_row_rule(revision, document, decode, row)
))]
pub fn decode_pause_row<T, S, E>(
    revision: Option<u64>,
    document: T,
    decode: impl FnOnce(T) -> Result<S, E>,
) -> Option<S> {
    if unpinned_pause(revision) {
        match decode(document) {
            Ok(sandbox) => Some(sandbox),
            Err(_) => None,
        }
    } else {
        None
    }
}

/// Preserve the two statuses that cannot use ordinary maintenance evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(class => ensures pause_status_rule(status, class)))]
pub fn pause_status(status: SandboxStatus) -> PauseStatus {
    match status {
        SandboxStatus::Active => PauseStatus::Active,
        SandboxStatus::Pausing => PauseStatus::Pausing,
        _ => PauseStatus::Other,
    }
}

/// Only the requested Sandbox can conclusively refuse an unpinned pause.
#[cfg_attr(verus_keep_ghost, verus_spec(refuse => ensures fast_ineligible_rule(requested, honours_keep_alive, row, refuse)))]
pub fn fast_ineligible(requested: &str, honours_keep_alive: bool, row: PauseSnapshot<'_>) -> bool {
    if row.sandbox_id != requested {
        return false;
    }
    match row.status {
        PauseStatus::Active => honours_keep_alive && row.always_on == Some(true),
        PauseStatus::Pausing => false,
        PauseStatus::Other => {
            let Some(sequence) = row.last_seq else {
                return false;
            };
            sequence >= 0
                && match row.desktop_fence {
                    DesktopFence::Absent => true,
                    DesktopFence::Integer(fence) => fence >= 0,
                    DesktopFence::Other => false,
                }
        }
    }
}

/// Apply the original keep-alive policy for the actual pause cause.
#[cfg_attr(verus_keep_ghost, verus_spec(refuse => ensures pause_cause_rule(requested, cause, row, refuse)))]
pub fn fast_ineligible_for_cause(
    requested: &str,
    cause: InactivityPauseCause,
    row: PauseSnapshot<'_>,
) -> bool {
    fast_ineligible(requested, cause.honours_keep_alive(), row)
}

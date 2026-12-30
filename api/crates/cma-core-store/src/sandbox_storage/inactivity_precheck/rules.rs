//! Decide whether a retained row can conclusively skip inactivity admission.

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

/// Only the requested Sandbox can conclusively refuse an unpinned pause.
#[cfg_attr(verus_keep_ghost, verus_spec(refuse => ensures fast_ineligible_rule(requested, revision, honours_keep_alive, row, refuse)))]
pub fn fast_ineligible(
    requested: &str,
    revision: Option<u64>,
    honours_keep_alive: bool,
    row: PauseSnapshot<'_>,
) -> bool {
    if !unpinned_pause(revision) || row.sandbox_id != requested {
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

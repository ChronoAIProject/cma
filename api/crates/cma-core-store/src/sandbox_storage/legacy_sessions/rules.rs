use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LegacySessionTarget<'a> {
    Sandbox(&'a str),
    Lease { sandbox: &'a str, session: &'a str },
}

pub use crate::sandbox_storage::desktop_lease_evidence::rules::MAX_SESSION_ID_BYTES;

/// A legacy row has only its three unversioned fields.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_field_count_rule(count, accepted)))]
pub fn legacy_field_count(count: usize) -> bool {
    count == crate::sandbox_storage::desktop_lease_evidence::rules::LEGACY_V1_FIELD_COUNT as usize
}

/// Validate the actual Sandbox and, for mutations, the bounded session identity.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures legacy_target_result_rule(target, accepted)))]
pub fn valid_legacy_target(target: LegacySessionTarget<'_>) -> bool {
    legacy_target(target)
}

/// Read the timestamp only for a valid target and only use successfully decoded time.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires legacy_target_rule(target) ==> time.requires(()),
    ensures legacy_timed_target_rule(target, time, accepted)
))]
pub fn valid_legacy_timed_target(
    target: LegacySessionTarget<'_>,
    time: impl FnOnce() -> Option<u64>,
) -> bool {
    legacy_target(target) && time().is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LegacySessionWrite {
    Renew,
    Close,
    ParentFence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyWriteRefusal {
    MissingSession,
    ParentConflict,
}

/// Refuse an unmatched renewal or parent fence and refence the parent after one changed lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_session_write_rule(write, count, result)))]
pub fn legacy_session_write(
    write: LegacySessionWrite,
    count: u64,
) -> Result<bool, LegacyWriteRefusal> {
    match write {
        LegacySessionWrite::Renew if count != 1 => Err(LegacyWriteRefusal::MissingSession),
        LegacySessionWrite::ParentFence if count != 1 => Err(LegacyWriteRefusal::ParentConflict),
        LegacySessionWrite::Renew | LegacySessionWrite::Close => Ok(count == 1),
        LegacySessionWrite::ParentFence => Ok(false),
    }
}

/// The timed and untimed paths share the same proved target decision.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures accepted == legacy_target_rule(target)))]
fn legacy_target(target: LegacySessionTarget<'_>) -> bool {
    match target {
        LegacySessionTarget::Sandbox(sandbox) => nonblank(sandbox),
        LegacySessionTarget::Lease { sandbox, session } => {
            nonblank(sandbox)
                && nonblank(session)
                && session.as_bytes().len() <= MAX_SESSION_ID_BYTES
        }
    }
}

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

/// The close path qualifies the original identity without reading a timestamp.
// formal: core — Pass the exact target and the absence of a timestamp observation. | legacy_target_and_time
pub fn valid_legacy_target(target: LegacySessionTarget<'_>) -> bool {
    legacy_target_and_time(target, None::<fn() -> Option<u64>>)
}

/// Request validation and observation reads also qualify the decoded timestamp.
// formal: core — Pass the original target and timestamp decoder to the shared rule. | legacy_target_and_time
pub fn valid_legacy_timed_target(
    target: LegacySessionTarget<'_>,
    time: impl FnOnce() -> Option<u64>,
) -> bool {
    legacy_target_and_time(target, Some(time))
}

/// Validate the exact target before reading any supplied timestamp.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires legacy_target_rule(target) ==> match time {
        None => true,
        Some(read) => read.requires(()),
    },
    ensures legacy_timed_target_rule(target, time, accepted)
))]
pub fn legacy_target_and_time(
    target: LegacySessionTarget<'_>,
    time: Option<impl FnOnce() -> Option<u64>>,
) -> bool {
    let valid = match target {
        LegacySessionTarget::Sandbox(sandbox) => nonblank(sandbox),
        LegacySessionTarget::Lease { sandbox, session } => {
            nonblank(sandbox)
                && nonblank(session)
                && session.as_bytes().len() <= MAX_SESSION_ID_BYTES
        }
    };
    valid
        && match time {
            None => true,
            Some(read) => read().is_some(),
        }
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

//! Destination selection and durable publication of a prepared Skill.
use crate::filesystem_rules::{path_components_equal, PathPart};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_destination_spec.rs");

/// Portable error observations for the installation journal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileFault {
    Absent,
    Occupied,
    Other,
}

/// A matching public receipt is insufficient with unfinished preparation and no private publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_publication_rule(published, prepared, result)))]
pub fn resume_publication(published: bool, prepared: Option<bool>) -> bool {
    published || matches!(prepared, Some(false))
}

/// A pending record must be a regular file with exactly one link before truncation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_record_rule(regular, links, result)))]
pub fn pending_record(regular: bool, links: u64) -> bool {
    regular && links == 1
}

/// Only exclusive receipt creation collisions report a reserved archive marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_conflict_rule(fault, result)))]
pub fn marker_conflict(fault: FileFault) -> bool {
    matches!(fault, FileFault::Occupied)
}

/// Upgrade requests must enter exchange custody before any first-install replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_upgrade_rule(upgrade, result)))]
pub fn pending_upgrade(upgrade: Option<u64>) -> bool {
    upgrade.is_some()
}

/// A descriptor-relative publish or exchange succeeds only at status zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_status_rule(status, result)))]
pub fn commit_status(status: i64) -> bool {
    status == 0
}

/// Both publication names must have the same normalized parent, including root and component count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_sibling_rule(target, stage, result)))]
pub fn stage_sibling(target: Option<&[PathPart<'_>]>, stage: Option<&[PathPart<'_>]>) -> bool {
    match (target, stage) {
        (Some(a), Some(b)) => a.len() == b.len() && path_components_equal(a, 0, b, 0, a.len()),
        (None, None) => true,
        _ => false,
    }
}

/// Only a missing private or public record can be treated as absent after a failed observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_absent_rule(fault, result)))]
pub fn stage_absent(fault: FileFault) -> bool {
    match fault { FileFault::Absent => true, _ => false }
}

/// Only a name collision may discard a pending identity and resume the next attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_collision_rule(fault, result)))]
pub fn stage_collision(fault: FileFault) -> bool {
    match fault { FileFault::Occupied => true, _ => false }
}

/// A stage probe can publish only after a missing entry; ordinary success means occupied.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures probe_allowed_rule(code, result)))]
pub fn probe_allowed(code: Option<&str>) -> bool {
    match code { Some(value) => crate::skill_custody::missing_entry(value), None => false }
}

/// An existing staging directory can be reopened for an independent directory check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_root_ready_rule(failure, result)))]
pub fn stage_root_ready(failure: Option<FileFault>) -> bool {
    match failure { None | Some(FileFault::Occupied) => true, _ => false }
}

/// Open only a directory, leaving non-directories to the archive file check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_directory_rule(mode, mask, directory, result)))]
pub fn open_directory(mode: u32, mask: u32, directory: u32) -> bool {
    mode & mask == directory
}

/// A required receipt must have a root marker in the observed listing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_expected_rule(receipt, observed, result)))]
pub fn marker_expected(receipt: Option<()>, observed: Option<&str>) -> bool {
    receipt.is_none() || observed.is_some()
}

/// Before reading a comparison entry require the opened device and inode to agree with stat.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures held_child_rule(observed, opened, result)))]
pub fn held_child(observed: (u64, u64), opened: (u64, u64)) -> bool {
    crate::skill_custody::held_directory(observed, opened)
}

/// Add the directory flag exclusively to recognized subdirectories.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_flags_rule(directory, read, flag, result)))]
pub fn archive_flags(directory: bool, read: i32, flag: i32) -> i32 {
    if directory { read | flag } else { read }
}

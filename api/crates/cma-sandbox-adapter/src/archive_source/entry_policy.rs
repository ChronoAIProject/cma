use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("entry_policy_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveEntryKind {
    Directory,
    File,
    Socket,
    Fifo,
    Symlink,
}

// libc 0.2.190 src/unix/{bsd/apple,linux_like}/mod.rs declares the same S_IFMT and type bits.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures archive_entry_kind_rule(mode, kind)))]
pub fn archive_entry_kind(mode: u32) -> Option<ArchiveEntryKind> {
    match mode & 0o17_0000 {
        0o4_0000 => Some(ArchiveEntryKind::Directory),
        0o10_0000 => Some(ArchiveEntryKind::File),
        0o14_0000 => Some(ArchiveEntryKind::Socket),
        0o1_0000 => Some(ArchiveEntryKind::Fifo),
        0o12_0000 => Some(ArchiveEntryKind::Symlink),
        _ => None,
    }
}

// Rule — readlinkat leaves room in the buffer only when the result is strictly below capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(length => ensures archive_symlink_bytes_rule(observed, capacity, length)))]
pub fn archive_symlink_bytes(observed: isize, capacity: usize) -> Option<usize> {
    if observed < 0 || observed as usize >= capacity {
        None
    } else {
        Some(observed as usize)
    }
}

// Rule — Only the observed Directory type can be opened for recursion.
#[cfg_attr(verus_keep_ghost, verus_spec(recurse => ensures archive_traverse_directory_rule(kind, recurse)))]
pub fn archive_traverses_directory(kind: ArchiveEntryKind) -> bool {
    matches!(kind, ArchiveEntryKind::Directory)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum Kind {
    Directory,
    File,
    Symlink { target: String },
    Socket,
    Fifo,
}

// Rule — Open only a file with at least one encoded path component.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archived_entry_readable_rule(kind, depth, result)))]
pub fn archived_entry_readable(kind: &Kind, depth: usize) -> bool {
    matches!(kind, Kind::File) && depth != 0
}

// Rule — Once an addition fails, a later success cannot clear the failure.
#[cfg_attr(verus_keep_ghost, verus_spec(failed => ensures archive_restore_failure_rule(previous_failure, addition, failed)))]
pub fn archive_restore_failed<T, E>(previous_failure: bool, addition: &Result<T, E>) -> bool {
    match addition {
        Ok(_) => previous_failure,
        Err(_) => true,
    }
}

// Rule — Only the first observed insertion at an original path may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(vacant => ensures archive_restore_slot_rule(previous, vacant)))]
pub fn archive_restore_slot_was_vacant(previous: &Option<Kind>) -> bool {
    matches!(previous, None)
}

// Rule — Preserve every decoded link byte. The host rejects an unusable target.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_restore_symlink_rule(target@, allowed)))]
pub fn archive_restore_symlink_allowed(target: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= target.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] target@[i] != 0,
        decreases target.len() - index,
    ))]
    while index < target.len() {
        if target[index] == 0 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(nested => ensures archive_nested_path_rule(depth, nested)))]
pub fn archive_nested_path(depth: usize) -> bool {
    depth > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_finish_allowed_rule(failed, allowed)))]
pub fn archive_finish_allowed(failed: bool) -> bool {
    !failed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveFilePlacement<'a, Path> {
    Create,
    Link(&'a Path),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_file_placement_rule(first, result)))]
pub fn archive_file_placement<Path>(first: Option<&Path>) -> ArchiveFilePlacement<'_, Path> {
    match first {
        Some(path) => ArchiveFilePlacement::Link(path),
        None => ArchiveFilePlacement::Create,
    }
}

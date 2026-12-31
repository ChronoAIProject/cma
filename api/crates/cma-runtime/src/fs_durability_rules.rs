//! Decide the order and scope of filesystem durability operations.

use crate::filesystem_rules::{path_components_equal, PathPart};

#[cfg(verus_keep_ghost)]
include!("fs_durability_rules_spec.rs");

// Linux statx(2) UAPI, include/uapi/linux/stat.h, STATX_MNT_ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STATX_MOUNT_ID_BIT: u32 = 0x1000;

/// Use a mount ID only when statx reports it in the returned mask.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_mount_rule(mask, mount, result)))]
pub fn durability_mount(mask: u32, mount: u64) -> Option<u64> {
    if mask & STATX_MOUNT_ID_BIT == 0 {
        None
    } else {
        Some(mount)
    }
}

/// A newly created filename requires a directory sync after its contents are durable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sync_new_entry_rule(existed, result)))]
pub fn sync_new_entry(existed: bool) -> bool {
    !existed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeEntry {
    File,
    Directory,
    IgnoreSymlink,
    Refuse,
}

/// Sync only the real files and directories. A symlink is ignored below the root.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_tree_rule(root, directory, regular, symlink, result)))]
pub fn durability_tree_entry(
    root: bool,
    directory: bool,
    regular: bool,
    symlink: bool,
) -> TreeEntry {
    if symlink {
        if root {
            TreeEntry::Refuse
        } else {
            TreeEntry::IgnoreSymlink
        }
    } else if regular && (root || !directory) {
        TreeEntry::File
    } else if directory {
        TreeEntry::Directory
    } else {
        TreeEntry::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncTarget {
    File,
    Directory,
}

/// Only the requested native file type may be synced through the opened handle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_sync_target_rule(target, regular, directory, result)))]
pub fn durability_sync_target(target: SyncTarget, regular: bool, directory: bool) -> bool {
    match target {
        SyncTarget::File => regular,
        SyncTarget::Directory => directory,
    }
}

/// Inline work for zero or one input. Return the ceiling chunk size for up to four workers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_chunk_rule(items, result)))]
pub fn durability_chunk_size(items: usize) -> Option<usize> {
    if items <= 1 {
        return None;
    }
    if items < 4 {
        return Some(1);
    }
    Some(1 + (items - 1) / 4)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SyncWorker<E> {
    Completed,
    Failed(E),
    Panicked,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SyncFailure<E> {
    Error(E),
    Panicked,
}

/// Retain the first unsuccessful worker in the original join order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_worker_failure_rule(previous, observed, result)))]
pub fn durability_worker_failure<E>(
    previous: Option<SyncFailure<E>>,
    observed: SyncWorker<E>,
) -> Option<SyncFailure<E>> {
    if previous.is_some() {
        return previous;
    }
    match observed {
        SyncWorker::Completed => None,
        SyncWorker::Failed(error) => Some(SyncFailure::Error(error)),
        SyncWorker::Panicked => Some(SyncFailure::Panicked),
    }
}

/// Sync the normalized common parent once, or both distinct parents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_distinct_parents_rule(left@, right@, result)))]
pub fn durability_distinct_parents(left: &[PathPart<'_>], right: &[PathPart<'_>]) -> bool {
    left.len() != right.len() || !path_components_equal(left, 0, right, 0, left.len())
}

/// When both parent syncs fail, report the source parent's exact error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_parent_result_rule(source, destination, result)))]
pub fn durability_parent_result<E>(
    source: Result<(), E>,
    destination: Result<(), E>,
) -> Result<(), E> {
    match source {
        Err(error) => Err(error),
        Ok(()) => destination,
    }
}

/// Handle the rename syscall's exact zero success code.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durable_rename_result_rule(status, result)))]
pub fn durable_rename_succeeded(status: i64) -> bool {
    status == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StageOpenFailure<E> {
    Collision,
    Other(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StageRetry<E> {
    Try(u16),
    Exhausted,
    Report(E),
}

/// A collision tries the next of 256 distinct names. Other open errors are returned unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_stage_retry_rule(index, failure, result)))]
pub fn durability_stage_retry<E>(index: u16, failure: StageOpenFailure<E>) -> StageRetry<E> {
    match failure {
        StageOpenFailure::Other(error) => StageRetry::Report(error),
        StageOpenFailure::Collision if index < 255 => StageRetry::Try(index + 1),
        StageOpenFailure::Collision => StageRetry::Exhausted,
    }
}

/// Each missing directory contributes its parent to the sync pass in creation order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_sync_order_rule(cursor, result)))]
pub fn durability_sync_order(cursor: usize) -> Option<usize> {
    if cursor == 0 {
        None
    } else {
        Some(cursor - 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryProbe {
    Missing,
    Observed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DirectoryCreation<P> {
    Create,
    CollectParent(P),
    MissingParent,
}

/// Continue collecting parents only when the filesystem reports a missing entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_directory_creation_rule(probe, parent, result)))]
pub fn durability_directory_creation<P>(
    probe: DirectoryProbe,
    parent: Option<P>,
) -> DirectoryCreation<P> {
    match (probe, parent) {
        (DirectoryProbe::Observed, _) => DirectoryCreation::Create,
        (DirectoryProbe::Missing, None) => DirectoryCreation::MissingParent,
        (DirectoryProbe::Missing, Some(parent)) => DirectoryCreation::CollectParent(parent),
    }
}

/// Zero directories leave a single supplied file to sync inline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures durability_file_only_rule(directories, result)))]
pub fn durability_file_only(directories: usize) -> bool {
    directories == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MountEvidence {
    MountId { mask: u32, id: u64 },
    Device(u64),
}

/// Linux supplies the mount ID when statx reports it. Other platforms supply a device.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_mount_identity_rule(evidence, result)))]
pub fn observed_mount_identity(evidence: MountEvidence) -> Option<u64> {
    match evidence {
        MountEvidence::MountId { mask, id } => durability_mount(mask, id),
        MountEvidence::Device(device) => Some(device),
    }
}

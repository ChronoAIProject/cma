//! Retained Agent slot receipt admission and publication.

use crate::enforcement::{bytes_at, exact_bytes};
use crate::filesystem_rules::{path_components_equal, PathPart};

#[cfg(verus_keep_ghost)]
include!("slot_receipt_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SLOT_RECORD: u64 = 16 * 1024;

/// Establish that the observed directory is on the current home device.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_home_directory_rule(home_directory, observed_directory, home_device, observed_device, result)))]
pub fn slot_home_directory(
    home_directory: bool,
    observed_directory: bool,
    home_device: u64,
    observed_device: u64,
) -> bool {
    home_directory && observed_directory && observed_device == home_device
}

/// Compare retained and observed inodes after current home membership is established.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_observed_inode_rule(expected, observed, result)))]
pub fn slot_observed_inode(expected: u64, observed: Option<u64>) -> bool {
    match observed {
        Some(inode) => inode == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnedSlotPath {
    Absent,
    Capture,
    Refuse,
}

/// Refuse a present path unless a retained receipt authorizes its inode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_slot_path_rule(expected, observed, result)))]
pub fn owned_slot_path(expected: Option<u64>, observed: Option<u64>) -> OwnedSlotPath {
    match observed {
        None => OwnedSlotPath::Absent,
        Some(observed) => match expected {
            Some(expected) if expected == observed => OwnedSlotPath::Capture,
            _ => OwnedSlotPath::Refuse,
        },
    }
}

/// Initial publication requires the exact populated adoption for the requested operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_slot_adoption_rule(current_home, populated, saved, requested, result)))]
pub fn initial_slot_adoption(
    current_home: bool,
    populated: bool,
    saved: (&[u8], &[u8]),
    requested: (&[u8], &[u8]),
) -> bool {
    !current_home
        && populated
        && exact_bytes(saved.0, requested.0)
        && exact_bytes(saved.1, requested.1)
}

/// The retained slot record must be a single-link regular file within the format bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_receipt_file_rule(regular, links, size, result)))]
pub fn slot_receipt_file(regular: bool, links: u64, size: u64) -> bool {
    regular && links == 1 && size <= MAX_SLOT_RECORD
}

/// A new receipt is subject to the same serialized size limit as the reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_receipt_size_rule(size, result)))]
pub fn slot_receipt_size(size: u64) -> bool {
    size <= MAX_SLOT_RECORD
}

/// Only the original slot name can supply a receipt to the requested slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_receipt_owner_rule(stored@, requested@, result)))]
pub fn slot_receipt_owner(stored: &[u8], requested: &[u8]) -> bool {
    exact_bytes(stored, requested)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingReceipt {
    Create,
    RemoveThenCreate,
    Refuse,
}

/// A missing pending entry is safe to create. Only a single-link regular file may be cleared.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_slot_receipt_rule(observed, result)))]
pub fn pending_slot_receipt(observed: Option<(bool, u64)>) -> PendingReceipt {
    match observed {
        None => PendingReceipt::Create,
        Some((true, 1)) => PendingReceipt::RemoveThenCreate,
        Some(_) => PendingReceipt::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotOperation {
    UseRetainedOperation,
    UseBranchSuffix(usize),
    Refuse,
}

/// A prepared branch must contain the exact slot prefix and one lowercase 64-digit operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_worktree_operation_rule(branch, prefix@, result)))]
pub fn slot_worktree_operation(branch: Option<&[u8]>, prefix: &[u8]) -> SlotOperation {
    use crate::enforcement::lower_hex;
    let Some(branch) = branch else {
        return SlotOperation::UseRetainedOperation;
    };
    if !bytes_at(branch, prefix, 0) {
        return SlotOperation::Refuse;
    }
    let first = prefix.len();
    if lower_hex(&branch[first..], 64) {
        SlotOperation::UseBranchSuffix(first)
    } else {
        SlotOperation::Refuse
    }
}

/// A different base commit cannot authorize inspection or removal of the retained branch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_branch_base_rule(observed@, expected@, result)))]
pub fn slot_branch_base(observed: &[u8], expected: &[u8]) -> bool {
    exact_bytes(observed, expected)
}

/// An explicit positive attempt selects the suffixed stage directory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_stage_attempt_rule(attempt, result)))]
pub fn slot_stage_attempt(attempt: u32) -> Option<u32> {
    if attempt == 0 {
        None
    } else {
        Some(attempt)
    }
}

/// One field of the stored writer lineage, including optional-section presence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SlotLineageField<'a> {
    Absent,
    Present,
    Text(&'a [u8]),
    Number(u64),
    Flag(bool),
    Directory(u64, u64),
    Path(&'a [crate::filesystem_rules::PathPart<'a>]),
}

/// Compare one corresponding retained field without flattening its type or identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_lineage_field_rule(left, right, result)))]
pub fn slot_lineage_field_matches(left: SlotLineageField<'_>, right: SlotLineageField<'_>) -> bool {
    use SlotLineageField::*;
    match (left, right) {
        (Absent, Absent) | (Present, Present) => true,
        (Text(left), Text(right)) => exact_bytes(left, right),
        (Number(left), Number(right)) => left == right,
        (Flag(left), Flag(right)) => left == right,
        (Directory(left_device, left_inode), Directory(right_device, right_inode)) => {
            left_device == right_device && left_inode == right_inode
        }
        (Path(left), Path(right)) => {
            left.len() == right.len()
                && crate::filesystem_rules::path_components_equal(left, 0, right, 0, left.len())
        }
        _ => false,
    }
}

/// A writer still owns the exact lineage only when every retained field agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_lineage_rule(left@, right@, result)))]
pub fn slot_lineage_matches(left: &[SlotLineageField<'_>], right: &[SlotLineageField<'_>]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left@.len() == right@.len(),
            forall |i: int| 0 <= i < index ==> same_slot_lineage_field(#[trigger] left@[i], right@[i]),
        decreases left@.len() - index,
    ))]
    while index < left.len() {
        if !slot_lineage_field_matches(left[index], right[index]) {
            return false;
        }
        index += 1;
    }
    true
}

/// A native Git registration link begins with the literal prefix and one space.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_registration_link_rule(link@, result)))]
pub fn slot_registration_link_offset(link: &[u8]) -> Option<usize> {
    if bytes_at(link, b"gitdir: ", 0) {
        Some(8)
    } else {
        None
    }
}

/// The native administrative directory suffix must provide one UTF-8 component.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_registration_name_rule(components, name, result)))]
pub fn slot_registration_name(components: usize, name: Option<&str>) -> Option<&str> {
    if components == 1 {
        name
    } else {
        None
    }
}

/// A Git registration's reverse link must name the exact observed Worktree link.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_reverse_link_rule(observed@, expected@, result)))]
pub fn slot_reverse_link_matches(observed: &[PathPart<'_>], expected: &[PathPart<'_>]) -> bool {
    observed.len() == expected.len()
        && path_components_equal(observed, 0, expected, 0, observed.len())
}

/// Only the exact retained operation may own the administrative lock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_registration_lock_rule(observed@, expected@, result)))]
pub fn slot_registration_lock_matches(observed: &[u8], expected: &[u8]) -> bool {
    exact_bytes(observed, expected)
}

/// A replacement Home may be published only after the existing Home and copied adoption are present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_prior_home_rule(populated, previous, result)))]
pub fn slot_prior_home<I>(populated: bool, previous: Option<I>) -> Option<I> {
    if populated {
        previous
    } else {
        None
    }
}

/// On replay, an already observed Home is checked in place before publication finishes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_initial_home_stage_rule(observed, result)))]
pub fn slot_initial_home_uses_stage<I>(observed: Option<I>) -> bool {
    observed.is_none()
}

/// Publication updates the writer only when the caller supplies a replacement writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_publication_writer_rule(previous, writer, result)))]
pub fn slot_publication_writer<W>(previous: Option<W>, writer: Option<W>) -> Option<W> {
    match writer {
        Some(writer) => Some(writer),
        None => previous,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotBranchWorkspace {
    Absent,
    Original,
    Successor,
}

/// Only the original Workspace can still own the retained slot branch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_branch_workspace_rule(observed, result)))]
pub fn slot_branch_workspace(observed: SlotBranchWorkspace) -> bool {
    matches!(observed, SlotBranchWorkspace::Original)
}

/// Delete the supplied ref without dereferencing it and only at its observed commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_branch_delete_rule(reference, commit, marker, result)))]
pub fn slot_branch_delete<'a>(reference: &'a str, commit: &'a str, marker: bool) -> Option<[&'a str; 5]> {
    if marker {
        Some(["update-ref", "--no-deref", "-d", reference, commit])
    } else {
        None
    }
}

//! Assign contiguous payload offsets to the sorted checkpoint files.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_layout_spec.rs");

use crate::enforcement::{checkpoint_payload, PayloadRefusal};

/// Preserve input order and allocate an offset only for a file.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_layout_rule(files@, limit, &result)))]
pub fn checkpoint_file_offsets(
    files: &[Option<u64>],
    limit: u64,
) -> Result<Vec<Option<u64>>, PayloadRefusal> {
    let mut offsets = Vec::new();
    let mut position = 0;
    let mut prefix = 0u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            position <= files@.len(),
            offsets@.len() == position,
            prefix as int == prefix_size(files@, position as nat),
            prefix <= limit,
            forall|i: int| 0 <= i < position ==> {
                let offset = #[trigger] offsets@[i];
                file_offset_at(files@, i, offset)
            },
            forall|i: int| 0 <= i <= position ==> #[trigger] prefix_size(files@, i as nat) <= limit,
        decreases files@.len() - position,
    ))]
    while position < files.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let next = (position + 1) as nat;
            assert(prefix_size(files@, next) == prefix_size(files@, position as nat)
                + file_size(files@[position as int]));
        }
        match files[position] {
            Some(bytes) => {
                let next = checkpoint_payload(prefix, bytes, limit)?;
                offsets.push(Some(prefix));
                prefix = next;
            }
            None => offsets.push(None),
        }
        position += 1;
    }
    Ok(offsets)
}

/// Compare the byte order used by String ordering in the manifest sorter.
#[cfg_attr(verus_keep_ghost, verus_spec(ordered => ensures checkpoint_name_order_rule(left@, right@, ordered)))]
pub fn checkpoint_name_ordered(left: &[u8], right: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left@.len(),
            index <= right@.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases left@.len() - index,
    ))]
    while index < left.len() && index < right.len() {
        if left[index] != right[index] {
            return left[index] < right[index];
        }
        index += 1;
    }
    left.len() <= right.len()
}

/// Check the ordering of the emitted manifest names before assigning offsets.
#[cfg_attr(verus_keep_ghost, verus_spec(ordered => ensures checkpoint_paths_order_rule(paths@, ordered)))]
pub fn checkpoint_paths_ordered(paths: &[&[u8]]) -> bool {
    if paths.len() < 2 {
        return true;
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= index <= paths@.len(),
            forall|i: int| 1 <= i < index ==> checkpoint_name_order_rule(paths@[i-1]@, (#[trigger] paths@[i])@, true),
        decreases paths@.len() - index,
    ))]
    while index < paths.len() {
        if !checkpoint_name_ordered(paths[index - 1], paths[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAYLOAD_BYTES: u64 = 16 * 1024 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Directory,
    File,
    Symlink,
}

/// The native traversal checks each observed file before reading its bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_manifest_payload_rule(offset, length, result)))]
pub fn checkpoint_manifest_payload(offset: u64, length: u64) -> Result<u64, PayloadRefusal> {
    checkpoint_payload(offset, length, MAX_PAYLOAD_BYTES)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CheckpointLayoutEntry<'a> {
    pub path: &'a [u8],
    pub kind: EntryKind,
    pub size: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutRefusal {
    Unordered,
    Payload(PayloadRefusal),
}

/// Check the order of the same entries whose file sizes define the payload layout.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_manifest_offsets_rule(entries@, &result)))]
pub fn checkpoint_manifest_offsets(
    entries: &[CheckpointLayoutEntry<'_>],
) -> Result<Vec<Option<u64>>, LayoutRefusal> {
    let mut files = Vec::new();
    let mut paths = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries@.len(),
            files@.len() == index,
            paths@.len() == index,
            forall|i: int| 0 <= i < index ==> (#[trigger] files@[i]) == manifest_file_size(entries@[i]),
            forall|i: int| 0 <= i < index ==> (#[trigger] paths@[i]) == entries@[i].path,
        decreases entries@.len() - index,
    ))]
    while index < entries.len() {
        let entry = entries[index];
        paths.push(entry.path);
        files.push(if matches!(entry.kind, EntryKind::File) {
            Some(entry.size)
        } else {
            None
        });
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(files@ =~= manifest_file_sizes(entries@));
        assert(paths@ =~= manifest_path_names(entries@));
    }
    if !checkpoint_paths_ordered(paths.as_slice()) {
        return Err(LayoutRefusal::Unordered);
    }
    match checkpoint_file_offsets(files.as_slice(), MAX_PAYLOAD_BYTES) {
        Ok(offsets) => Ok(offsets),
        Err(refusal) => Err(LayoutRefusal::Payload(refusal)),
    }
}

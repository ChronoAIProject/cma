//! Decide which observed paths and files the migration reader can use.

use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;

use serde::{Deserialize, Serialize};

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_io_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImportComponent {
    Accepted,
    SingleNameRequired,
    NullByte,
}

// Rule — Refuse a non-component before reporting a NUL that cannot be passed to openat.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures import_component_rule(name@, result),
))]
pub fn import_component(name: &[u8]) -> ImportComponent {
    if name.is_empty() || exact_bytes(name, b".") || exact_bytes(name, b"..") {
        return ImportComponent::SingleNameRequired;
    }
    let mut index = 0;
    let mut nul = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= name@.len(),
            !import_dot_name(name@),
            name@.len() > 0,
            forall|i: int| 0 <= i < index ==> #[trigger] name@[i] != b'/',
            nul <==> exists|i: int| 0 <= i < index && #[trigger] name@[i] == 0,
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if name[index] == b'/' {
            return ImportComponent::SingleNameRequired;
        }
        nul = nul || name[index] == 0;
        index += 1;
    }
    if nul {
        ImportComponent::NullByte
    } else {
        ImportComponent::Accepted
    }
}

// Rule — Inventory enumeration skips only the two directory navigation entries.
#[cfg_attr(verus_keep_ghost, verus_spec(skip =>
    ensures import_directory_skip_rule(name@, skip),
))]
pub fn import_directory_skips(name: &[u8]) -> bool {
    exact_bytes(name, b".") || exact_bytes(name, b"..")
}

// Rule — A regular observed file fits through the configured byte limit and belongs to the observed effective user.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures import_owned_file_rule(regular, size, limit, uid, owner, allowed),
))]
pub fn import_owned_file(regular: bool, size: u64, limit: u64, uid: u32, owner: u32) -> bool {
    regular && size <= limit && uid == owner
}

// Rule — Private inspection accepts exactly one link and no group or other permission bits.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures import_private_mode_rule(links, mode, allowed),
))]
pub fn import_private_mode(links: u64, mode: u32) -> bool {
    links == 1 && mode & 0o077 == 0
}

// Rule — The read length must equal the size on the held descriptor.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    ensures import_read_size_rule(read, expected, complete),
))]
pub fn import_read_size_matches(read: u64, expected: u64) -> bool {
    read == expected
}

// Rule — Hash accounting asks for at most the remaining bytes and never exceeds the current buffer.
#[cfg_attr(verus_keep_ghost, verus_spec(chunk =>
    ensures import_hash_chunk_rule(remaining, buffer, chunk),
))]
pub fn import_hash_chunk(remaining: u64, buffer: u64) -> u64 {
    if remaining < buffer {
        remaining
    } else {
        buffer
    }
}

// Rule — Private inventory records require ownership, a regular file and no sharing.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures import_private_file_rule(regular, links, mode, uid, owner, allowed),
))]
pub fn import_private_file(regular: bool, links: u64, mode: u32, uid: u32, owner: u32) -> bool {
    regular && import_private_mode(links, mode) && uid == owner
}

// Rule — Apply the same custody checks with the caller's exact byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures import_bounded_private_file_rule(regular, size, limit, links, mode, uid, owner, allowed),
))]
pub fn import_bounded_private_file(
    regular: bool,
    size: u64,
    limit: u64,
    links: u64,
    mode: u32,
    uid: u32,
    owner: u32,
) -> bool {
    import_owned_file(regular, size, limit, uid, owner) && import_private_mode(links, mode)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Identity {
    pub device: u64,
    pub inode: u64,
    pub bytes: u64,
    pub mode: u32,
    pub links: u64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}

impl Clone for Identity {
    // formal: no decision — Copy each retained field without changing either timestamp.
    fn clone(&self) -> Self {
        Self {
            device: self.device,
            inode: self.inode,
            bytes: self.bytes,
            mode: self.mode,
            links: self.links,
            modified: self.modified,
            changed: self.changed,
        }
    }
}

impl From<Metadata> for Identity {
    // formal: no decision — Copy the observed fields into the retained record.
    fn from(metadata: Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            bytes: metadata.len(),
            mode: metadata.mode(),
            links: metadata.nlink(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

impl Identity {
    // Rule — A sealed inventory file has one link and only the owner read permission.
    #[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
        ensures import_sealed_mode_rule(self.links, self.mode, allowed),
    ))]
    pub fn sealed_file(&self) -> bool {
        self.mode & 0o777 == 0o400 && self.links == 1
    }

    // formal: no decision — Return the stored seconds and nanoseconds without conversion.
    pub fn modification_time(&self) -> (i64, i64) {
        self.modified
    }
}

// Rule — Reopening a file must preserve every observed field of its retained descriptor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures import_file_identity_rule(*retained, *observed, result),
))]
pub fn import_file_identity_matches(retained: &Identity, observed: &Identity) -> bool {
    retained.device == observed.device
        && retained.inode == observed.inode
        && retained.bytes == observed.bytes
        && retained.mode == observed.mode
        && retained.links == observed.links
        && retained.modified == observed.modified
        && retained.changed == observed.changed
}

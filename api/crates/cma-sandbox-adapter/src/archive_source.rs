//! Read-only, descriptor-relative full-tree capture for a release-fenced snapshot.
//! Never follows symlinks or opens special files. No method mutates source data.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};

use std::os::unix::fs::MetadataExt;
use std::{
    fs::{File, Metadata},
    io::Read,
    path::Path,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub(super) mod attributes;
pub mod attributes_policy;
mod directory;
pub mod directory_observation;
pub mod directory_policy;
pub mod entry_policy;
pub mod metadata_policy;
pub mod private_file_policy;
pub mod read_policy;
mod restore;
pub(super) mod socket;
pub mod socket_policy;
pub mod tree_identity;
pub mod tree_limits;
use directory::Directory;
use metadata_policy::archive_metadata_matches;
pub use metadata_policy::SourceMetadata;
use private_file_policy::{
    archive_evidence_matches, archive_file_mode_allowed, archive_owner_size_allowed,
    archive_private_probe_length, archive_private_read_bound, archive_publication_parent_allowed,
};
use read_policy::{
    archive_buffer_has_room, archive_buffer_read, archive_read_advance, archive_read_step,
    ArchiveBufferRead, ArchiveReadAdvance, ArchiveReadStep,
};
pub use restore::RestoreTree;
use tree_limits::{archive_depth_allowed, archive_entry_slot_available};
pub const CHUNK_BYTES: usize = 4 * 1024 * 1024;
pub type Result<T> = std::result::Result<T, &'static str>;
pub(super) const INVALID: &str = "archive source is unavailable, unsupported or changed";

// formal: core — Resolve the original descriptor-relative private file and check the observed byte bound. | archive_source::private_file_policy::archive_private_read_bound
pub fn read_private_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let parent = Directory::root(path.parent().ok_or(INVALID)?)?;
    let file = parent.file(path.file_name().ok_or(INVALID)?.as_bytes())?;
    private_bytes(&file, limit)
}
// formal: core — Check effective ownership, private permissions and both observed byte limits. | archive_source::private_file_policy::archive_owner_size_allowed
fn private_bytes(file: &File, limit: usize) -> Result<Vec<u8>> {
    let metadata = file.metadata().map_err(|_| INVALID)?;
    if !archive_file_mode_allowed(metadata.mode())
        || !archive_owner_size_allowed(
            metadata.uid(),
            unsafe { libc::geteuid() },
            metadata.len(),
            limit as u64,
        )
    {
        return Err(INVALID);
    }
    let probe_length = archive_private_probe_length(limit as u64).ok_or(INVALID)?;
    let mut bytes = Vec::new();
    file.take(probe_length)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if !archive_private_read_bound(bytes.len(), limit) {
        return Err(INVALID);
    }
    Ok(bytes)
}

/// Create immutable private evidence through its retained parent descriptor.
/// A retry may reconcile identical bytes but cannot overwrite an earlier result.
// formal: core — Reuse the checked publication path and its exact existing-byte reconciliation. | archive_source::private_file_policy::archive_evidence_matches
pub fn publish_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    publish_private_file_with_sync(path, bytes, File::sync_all, Directory::sync)
}

// formal: core — Check the retained parent and reconcile only the complete original evidence bytes. | archive_source::private_file_policy::archive_evidence_matches
fn publish_private_file_with_sync(
    path: &Path,
    bytes: &[u8],
    sync_file: impl FnOnce(&File) -> std::io::Result<()>,
    sync_parent: impl FnOnce(&Directory) -> Result<()>,
) -> Result<()> {
    use std::{io::Write, os::unix::ffi::OsStrExt};
    let parent = Directory::root(path.parent().ok_or(INVALID)?)?;
    let metadata = parent.metadata()?;
    if !archive_publication_parent_allowed(
        metadata.uid(),
        unsafe { libc::geteuid() },
        metadata.mode(),
    ) {
        return Err(INVALID);
    }
    let name = path.file_name().ok_or(INVALID)?.as_bytes();
    let file = if let Some(mut file) = parent.create_private(name)? {
        file.write_all(bytes).map_err(|_| INVALID)?;
        file
    } else {
        let file = parent.file(name)?;
        let stored = private_bytes(&file, bytes.len())?;
        if !archive_evidence_matches(&stored, bytes) {
            return Err(INVALID);
        }
        file
    };
    sync_file(&file).map_err(|_| INVALID)?;
    sync_parent(&parent)
}

impl From<&Metadata> for SourceMetadata {
    // formal: no decision — Copy the original metadata fields with their established timestamp precision.
    fn from(m: &Metadata) -> Self {
        Self {
            device: m.dev(),
            inode: m.ino(),
            mode: m.mode(),
            uid: m.uid(),
            gid: m.gid(),
            length: m.len(),
            links: m.nlink(),
            modified_seconds: m.mtime(),
            modified_nanos: m.mtime_nsec(),
            changed_seconds: m.ctime(),
            changed_nanos: m.ctime_nsec(),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Entry {
    pub attributes: Vec<(String, String)>,
    /// Each component is losslessly encoded; absolute paths never enter object keys.
    pub path: Vec<String>,
    pub metadata: SourceMetadata,
    pub kind: Kind,
}
pub use entry_policy::Kind;

pub struct SnapshotTree {
    root: Directory,
    pub entries: Vec<Entry>,
}
impl SnapshotTree {
    // formal: core — Capture the same bounded source tree from the retained root. | archive_source::tree_limits::archive_entry_slot_available
    pub fn open(path: &Path) -> Result<Self> {
        let root = Directory::root(path)?;
        let mut entries = Vec::new();
        walk(&root, &[], &mut entries)?;
        Ok(Self { root, entries })
    }
    // formal: core — Open only the recorded nonempty file path with matching observed metadata. | archive_source::entry_policy::archived_entry_readable
    pub fn reader(&self, entry: &Entry) -> Result<SourceReader> {
        if !entry_policy::archived_entry_readable(&entry.kind, entry.path.len()) {
            return Err(INVALID);
        }
        let mut parent = self.root.clone_dir()?;
        let (name, components) = entry.path.split_last().ok_or(INVALID)?;
        for component in components {
            parent = parent.child(&decode(component)?)?;
        }
        let file = parent.file(&decode(name)?)?;
        let observed = SourceMetadata::from(&file.metadata().map_err(|_| INVALID)?);
        if !archive_metadata_matches(&entry.metadata, &observed) {
            return Err(INVALID);
        }
        Ok(SourceReader {
            file,
            expected: entry.metadata.clone(),
            read: 0,
        })
    }
    // formal: core — Require exact equality with the newly observed whole tree. | archive_source::tree_identity::archive_tree_matches
    pub fn verify_unchanged(&self) -> Result<()> {
        let mut current = Vec::new();
        walk(&self.root, &[], &mut current)?;
        if tree_identity::archive_tree_matches(&self.entries, &current) {
            Ok(())
        } else {
            Err(INVALID)
        }
    }
}
pub struct SourceReader {
    file: File,
    expected: SourceMetadata,
    read: u64,
}
impl SourceReader {
    // formal: core — Advance the observed bytes, require exact EOF, and compare anchored metadata. | archive_source::read_policy::archive_read_step
    pub fn chunk(&mut self) -> Result<Option<Vec<u8>>> {
        let mut bytes = vec![0; CHUNK_BYTES];
        let mut size = 0;
        while archive_buffer_has_room(size, bytes.len()) {
            let observed = self.file.read(&mut bytes[size..]).map_err(|_| INVALID)?;
            match archive_buffer_read(size, observed, bytes.len()) {
                ArchiveBufferRead::Finished => break,
                ArchiveBufferRead::Advance(next) => size = next,
                ArchiveBufferRead::Refuse => return Err(INVALID),
            }
        }
        match archive_read_advance(self.read, size as u64, self.expected.length) {
            ArchiveReadAdvance::Overflow => return Err(INVALID),
            ArchiveReadAdvance::BeyondLength(total) => {
                self.read = total;
                return Err(INVALID);
            }
            ArchiveReadAdvance::WithinLength(total) => self.read = total,
        }
        match archive_read_step(size, self.read, self.expected.length) {
            ArchiveReadStep::YieldChunk => {
                bytes.truncate(size);
                Ok(Some(bytes))
            }
            ArchiveReadStep::VerifyEnd => {
                let observed = SourceMetadata::from(&self.file.metadata().map_err(|_| INVALID)?);
                if !archive_metadata_matches(&self.expected, &observed) {
                    return Err(INVALID);
                }
                Ok(None)
            }
            ArchiveReadStep::RefuseEnd => Err(INVALID),
        }
    }
}
// formal: core — Decode the stored component and retain the exact native bytes on admission. | archive_source::socket_policy::socket_component_allowed
fn decode(value: &str) -> Result<Vec<u8>> {
    let bytes = STANDARD.decode(value).map_err(|_| INVALID)?;
    if !socket_policy::socket_component_allowed(&bytes) {
        return Err(INVALID);
    }
    Ok(bytes)
}
// formal: core — Apply the tree bounds, recurse only into the recorded Directory kind and require anchored metadata equality. | archive_source::entry_policy::archive_traverses_directory
fn walk(dir: &Directory, path: &[String], entries: &mut Vec<Entry>) -> Result<()> {
    if !archive_depth_allowed(path.len()) || !archive_entry_slot_available(entries.len()) {
        return Err(INVALID);
    }
    entries.push(Entry {
        attributes: dir.attributes(None)?,
        path: path.to_vec(),
        metadata: SourceMetadata::from(&dir.metadata()?),
        kind: Kind::Directory,
    });
    for name in dir.names()? {
        if !archive_entry_slot_available(entries.len()) {
            return Err(INVALID);
        }
        let mut child = path.to_vec();
        child.push(STANDARD.encode(&name));
        let (metadata, observed_kind, kind) = dir.entry(&name)?;
        if entry_policy::archive_traverses_directory(observed_kind) {
            let opened = dir.child(&name)?;
            let observed = SourceMetadata::from(&opened.metadata()?);
            if !archive_metadata_matches(&metadata, &observed) {
                return Err(INVALID);
            }
            walk(&opened, &child, entries)?;
        } else {
            entries.push(Entry {
                attributes: dir.attributes(Some(&name))?,
                path: child,
                metadata,
                kind,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

//! Reconstruction only into a new private directory. No execution or replay.
use super::entry_policy::{
    archive_file_placement, archive_finish_allowed, archive_nested_path, archive_restore_failed,
    archive_restore_slot_was_vacant, archive_restore_symlink_allowed, archived_entry_readable,
    ArchiveFilePlacement,
};
use super::read_policy::{archive_restore_digest_matches, archive_restore_length_matches};
use super::tree_identity::archive_restored_members_match;
use super::*;
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::{
    ffi::OsStringExt,
    fs::{DirBuilderExt, OpenOptionsExt},
};
use std::path::PathBuf;

pub struct RestoreTree {
    root: PathBuf,
    expected: BTreeMap<Vec<String>, Kind>,
    links: BTreeMap<(u64, u64), PathBuf>,
    failed: bool,
}
impl RestoreTree {
    // formal: core — Apply the checked parent authority before creating the private directory. | archive_source::private_file_policy::archive_publication_parent_allowed
    pub fn create(path: &Path) -> Result<Self> {
        // Resolve ancestors without following links before creating an exclusive
        // directory. The private operator account must also own its parent.
        let parent = Directory::root(path.parent().ok_or(INVALID)?)?;
        let metadata = parent.metadata()?;
        if !archive_publication_parent_allowed(
            metadata.uid(),
            unsafe { libc::geteuid() },
            metadata.mode(),
        ) {
            return Err(INVALID);
        }
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|_| INVALID)?;
        Directory::root(path)?;
        Ok(Self {
            root: path.to_path_buf(),
            expected: BTreeMap::new(),
            links: BTreeMap::new(),
            failed: false,
        })
    }
    // formal: no decision — Expose the original reconstruction root unchanged.
    pub fn path(&self) -> &Path {
        &self.root
    }
    // formal: core — Decode the ordered relative components and reuse the checked parent traversal. | archive_source::socket_policy::socket_component_allowed
    fn destination(&self, entry: &Entry) -> Result<PathBuf> {
        let mut path = self.root.clone();
        for part in &entry.path {
            path.push(std::ffi::OsString::from_vec(decode(part)?));
        }
        if archive_nested_path(entry.path.len()) {
            Directory::root(path.parent().ok_or(INVALID)?)?;
        }
        Ok(path)
    }
    // formal: core — Retain the first failed observation in the reconstruction latch. | archive_source::entry_policy::archive_restore_failed
    pub fn add(&mut self, entry: &Entry) -> Result<Option<File>> {
        let result = self.add_entry(entry);
        self.failed = archive_restore_failed(self.failed, &result);
        result
    }
    // formal: core — Reserve the exact archived path and perform only the admitted entry operation. | archive_source::entry_policy::archive_restore_slot_was_vacant
    fn add_entry(&mut self, entry: &Entry) -> Result<Option<File>> {
        let previous = self.expected.insert(entry.path.clone(), entry.kind.clone());
        if !archive_restore_slot_was_vacant(&previous) {
            return Err(INVALID);
        }
        let path = self.destination(entry)?;
        match &entry.kind {
            Kind::Directory => {
                if archive_nested_path(entry.path.len()) {
                    std::fs::DirBuilder::new()
                        .mode(0o700)
                        .create(path)
                        .map_err(|_| INVALID)?;
                }
                Ok(None)
            }
            Kind::File => {
                if !archived_entry_readable(&entry.kind, entry.path.len()) {
                    return Err(INVALID);
                }
                let identity = (entry.metadata.device, entry.metadata.inode);
                match archive_file_placement(self.links.get(&identity)) {
                    ArchiveFilePlacement::Link(first) => {
                        std::fs::hard_link(first, &path).map_err(|_| INVALID)?;
                        // Verify this alias independently; never write through it.
                        Ok(None)
                    }
                    ArchiveFilePlacement::Create => {
                        let file = std::fs::OpenOptions::new()
                            .create_new(true)
                            .write(true)
                            .mode(0o600)
                            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                            .open(&path)
                            .map_err(|_| INVALID)?;
                        self.links.insert(identity, path);
                        Ok(Some(file))
                    }
                }
            }
            Kind::Symlink { target } => {
                let target = STANDARD.decode(target).map_err(|_| INVALID)?;
                if !archive_restore_symlink_allowed(&target) {
                    return Err(INVALID);
                }
                std::os::unix::fs::symlink(std::ffi::OsString::from_vec(target), path)
                    .map_err(|_| INVALID)?;
                Ok(None)
            }
            // Sockets are ephemeral processes, not durable file data. The
            // manifest retains their metadata; reconstruct a closed socket.
            Kind::Socket => {
                let parent = Directory::root(path.parent().ok_or(INVALID)?)?;
                parent.socket(&decode(entry.path.last().ok_or(INVALID)?)?)?;
                Ok(None)
            }
            Kind::Fifo => {
                use std::os::unix::ffi::OsStrExt;
                let path =
                    std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| INVALID)?;
                if !socket_policy::socket_call_succeeded(unsafe {
                    libc::mkfifo(path.as_ptr(), 0o600)
                }) {
                    return Err(INVALID);
                }
                Ok(None)
            }
        }
    }
    // formal: core — Check the exact recorded length and digest before syncing the parent. | archive_source::read_policy::archive_restore_digest_matches
    pub fn verify_file(&self, entry: &Entry, expected_sha: &str) -> Result<()> {
        use sha2::{Digest, Sha256};
        let path = self.destination(entry)?;
        let directory = Directory::root(path.parent().ok_or(INVALID)?)?;
        let file = directory.file(&decode(entry.path.last().ok_or(INVALID)?)?)?;
        let metadata = SourceMetadata::from(&file.metadata().map_err(|_| INVALID)?);
        if !archive_restore_length_matches(metadata.length, entry.metadata.length) {
            return Err(INVALID);
        }
        let mut reader = SourceReader {
            file,
            expected: metadata,
            read: 0,
        };
        let mut hash = Sha256::new();
        while let Some(chunk) = reader.chunk()? {
            hash.update(chunk);
        }
        if !archive_restore_digest_matches(&format!("{:x}", hash.finalize()), expected_sha) {
            return Err(INVALID);
        }
        File::open(path.parent().ok_or(INVALID)?)
            .map_err(|_| INVALID)?
            .sync_all()
            .map_err(|_| INVALID)
    }
    // formal: core — Require the complete recorded path and kind sequence before syncing the root. | archive_source::tree_identity::archive_restored_members_match
    pub fn finish(&self) -> Result<()> {
        if !archive_finish_allowed(self.failed) {
            return Err(INVALID);
        }
        let tree = SnapshotTree::open(&self.root)?;
        let found = tree
            .entries
            .into_iter()
            .map(|e| (e.path, e.kind))
            .collect::<BTreeMap<_, _>>();
        let expected: Vec<_> = self
            .expected
            .iter()
            .map(|(path, kind)| (path.as_slice(), kind))
            .collect();
        let observed: Vec<_> = found
            .iter()
            .map(|(path, kind)| (path.as_slice(), kind))
            .collect();
        if !archive_restored_members_match(&expected, &observed) {
            return Err(INVALID);
        }
        File::open(&self.root)
            .map_err(|_| INVALID)?
            .sync_all()
            .map_err(|_| INVALID)
    }
    // formal: no decision — Forward the original byte slice to the held file's write operation.
    pub fn write_chunk(file: &mut File, bytes: &[u8]) -> Result<()> {
        file.write_all(bytes).map_err(|_| INVALID)
    }
}

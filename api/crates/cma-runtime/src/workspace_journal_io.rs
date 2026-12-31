use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use cma_runtime::workspace_journal_rules::{
    shared_move_component, shared_move_live_device, shared_move_live_inode, shared_move_marker_matches,
    shared_move_private, shared_move_recovery, shared_move_source_allowed, shared_move_uses_artifact_name,
    workspace_journal_bytes, workspace_journal_commit, workspace_journal_directory,
    workspace_journal_entry_bound, workspace_journal_file, workspace_journal_name,
    workspace_journal_path_matches, workspace_journal_path_parts, workspace_observed_absence,
    workspace_observed_entry, SharedMovePrivate, SharedMoveRecovery, WorkspaceJournalCommit,
    WorkspaceJournalErrorKind, WorkspaceJournalFile, WorkspaceJournalPathParts, MAX_JOURNAL_BYTES,
};
use cma_runtime::workspace_journal_rules::WorkspaceJournalFile as FileKind;
use sha2::{Digest, Sha256};

use super::{corrupt, io_error, Record, Status};
use crate::failure::Result;
#[cfg(test)]
use crate::failure::RuntimeError;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);
const TEMP_PREFIX: &str = ".workspace-journal-";
const TEMP_SUFFIX: &str = ".tmp";

use crate::workspace_removal_intent::{read_cleanup, save_cleanup};
use crate::workspace_removal_paths::{
    artifact_workspace, checked_directory, trash_destination,
    trash_identity_error as trash_invalid, trash_io_error,
};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SharedMove {
    pub relative: PathBuf,
    pub workspace: Option<String>,
    pub operation: String,
    pub identity: (u64, u64),
}

// This lock spans the recorded move and its publication. It also lets a
// replacement sweeper tell an active move apart from an interrupted one.
// formal: no decision — Open the supplied root with fixed no-follow directory flags.
pub(crate) fn shared_move_lock(root: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(root)
        .map_err(trash_io_error)
}

impl SharedMove {
    // formal: core — Build the private shared-move name from the checked native component. | workspace_journal_rules::shared_move_component
    pub(crate) fn private(&self, root: &Path) -> Result<PathBuf> {
        let held = trash_destination(
            root,
            &self.relative,
            self.identity,
            &self.operation,
            None,
            true,
        )?;
        let name = shared_move_component(held.file_name().and_then(|name| name.to_str()))
            .map_err(|()| trash_invalid())?;
        Ok(root.join(format!(".shared-{name}")))
    }

    // formal: core — Select the observed Workspace name or the checked unbound artifact name. | workspace_journal_rules::shared_move_uses_artifact_name
    pub(crate) fn ready(&self, root: &Path) -> Result<PathBuf> {
        let ready = trash_destination(
            root,
            &self.relative,
            self.identity,
            &self.operation,
            self.workspace.as_deref(),
            false,
        )?;
        if !shared_move_uses_artifact_name(self.workspace.as_deref()) {
            return Ok(ready);
        }
        let name = ready
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(trash_invalid)?;
        Ok(root.join(format!("~artifact-{name}")))
    }

    // formal: core — Hash the exact checked private component into the publication receipt name. | workspace_journal_rules::shared_move_component
    fn record(&self, root: &Path) -> Result<PathBuf> {
        let private = self.private(root)?;
        let name = shared_move_component(private.file_name()).map_err(|()| trash_invalid())?;
        Ok(root.join(format!(
            ".publish-{:x}",
            Sha256::digest(name.as_encoded_bytes())
        )))
    }

    // formal: core — Write the supplied statement only at its checked receipt path. | workspace_journal_rules::shared_move_component
    pub(crate) fn persist(&self, root: &Path) -> Result<()> {
        save_cleanup(&self.record(root)?, self)
    }

    // formal: core — Observe and publish the exact isolated directory after checking the inode and marker. | workspace_journal_rules::shared_move_private
    pub(crate) fn publish(&self, home: &Path, root: &Path) -> Result<()> {
        self.sync_source_ancestor(home)?;
        let private = self.private(root)?;
        let private_relative = private.strip_prefix(home).map_err(|_| trash_invalid())?;
        let metadata = checked_directory(home, private_relative)?;
        match shared_move_private(
            self.identity.1,
            metadata.ino(),
            self.workspace.as_deref().map(str::as_bytes),
        ) {
            SharedMovePrivate::Refuse => return Err(trash_invalid()),
            SharedMovePrivate::Publish => {}
            SharedMovePrivate::RequireMarker(expected) => {
                let marked = artifact_workspace(&private).ok().flatten();
                if !shared_move_marker_matches(expected, marked.as_deref().map(str::as_bytes)) {
                    return Err(trash_invalid());
                }
            }
        }
        crate::fs_durability::rename_noreplace(&private, &self.ready(root)?)
            .map_err(trash_io_error)?;
        crate::fs_durability::remove_file(&self.record(root)?).map_err(trash_io_error)
    }

    // formal: core — Inspect the original source and sync the proved ancestor path. | workspace_journal_rules::shared_move_live_inode
    fn sync_source_ancestor(&self, home: &Path) -> Result<()> {
        let parent = self.relative.parent().ok_or_else(trash_invalid)?;
        let ancestor = existing_trash_source_ancestor(home, parent)?;
        if workspace_journal_path_matches(
            &crate::paths::path_parts(&ancestor),
            &crate::paths::path_parts(&home.join(parent)),
        ) {
            match observe_journal_entry(std::fs::symlink_metadata(home.join(&self.relative)))
                .map_err(trash_io_error)?
            {
                Some(metadata)
                    if shared_move_live_inode(metadata.ino(), self.identity.1)
                        && shared_move_live_device(
                            metadata.dev(),
                            std::fs::symlink_metadata(home)
                                .map_err(trash_io_error)?
                                .dev(),
                        ) =>
                {
                    return Err(trash_invalid())
                }
                Some(_) | None => {}
            }
        }
        crate::fs_durability::sync_directory(&ancestor).map_err(trash_io_error)
    }
}

// formal: core — Inspect ancestors in native order and check the first existing directory. | workspace_journal_rules::workspace_observed_entry
pub(super) fn existing_trash_source_ancestor(home: &Path, parent: &Path) -> Result<PathBuf> {
    for relative in parent.ancestors() {
        let ancestor = home.join(relative);
        let observed = observe_journal_entry(std::fs::symlink_metadata(&ancestor))
            .map_err(trash_io_error)?;
        if observed.is_some() {
            checked_directory(home, relative)?;
            return Ok(ancestor);
        }
    }
    Err(trash_invalid())
}

// formal: core — Pass the native error and its kind to the checked absence rule. | workspace_journal_rules::workspace_observed_entry
pub(super) fn observe_journal_entry<T>(observed: std::io::Result<T>) -> std::io::Result<Option<T>> {
    workspace_observed_entry(observed.map_err(|error| {
        let kind = match error.kind() {
            std::io::ErrorKind::NotFound => WorkspaceJournalErrorKind::NotFound,
            _ => WorkspaceJournalErrorKind::Other,
        };
        (kind, error)
    }))
}

// formal: core — Validate the retained receipt and carry out the checked action for the observed private entry. | workspace_journal_rules::shared_move_recovery
pub(crate) fn recover_shared_move(home: &Path, root: &Path, record: &Path) -> Result<()> {
    recover_shared_move_with_probe(home, root, record, |path| std::fs::symlink_metadata(path))
}

// formal: core — Apply the checked recovery effect only after observing the exact private entry. | workspace_journal_rules::shared_move_recovery
fn recover_shared_move_with_probe(
    home: &Path,
    root: &Path,
    record: &Path,
    observe_private: impl FnOnce(&Path) -> std::io::Result<std::fs::Metadata>,
) -> Result<()> {
    let lock = shared_move_lock(root)?;
    if lock.try_lock().is_err() {
        return Ok(());
    }
    let Some(saved) = read_cleanup::<SharedMove>(record)? else {
        return Ok(());
    };
    let relative = saved.relative.to_str().ok_or_else(trash_invalid)?;
    crate::paths::safe_relative(relative, "shared trash source")?;
    if !shared_move_source_allowed(&crate::paths::path_parts(&saved.relative))
        || !workspace_journal_path_matches(
            &crate::paths::path_parts(&saved.record(root)?),
            &crate::paths::path_parts(record),
        )
    {
        return Err(trash_invalid());
    }
    let private_present = observe_journal_entry(observe_private(&saved.private(root)?))
        .map_err(trash_io_error)?
        .is_some();
    match shared_move_recovery(private_present) {
        SharedMoveRecovery::Publish => saved.publish(home, root),
        SharedMoveRecovery::RemoveReceipt => {
            crate::fs_durability::remove_file(record).map_err(trash_io_error)
        }
    }
}

pub(super) struct JournalFile {
    pub path: PathBuf,
    pub record: Record,
    kind: WorkspaceJournalFile,
}

// formal: core — Treat a missing journal as absent using the checked filesystem observation. | workspace_journal_rules::workspace_observed_absence
pub(crate) fn is_absent(state_root: &Path) -> bool {
    workspace_observed_absence(observe_journal_entry(
        std::fs::symlink_metadata(journal_directory(state_root)),
    ))
}

// formal: core — Inspect and read the permitted directory and entries with the checked bounds. | workspace_journal_rules::workspace_journal_entry_bound
pub(super) fn scan(state_root: &Path) -> Result<Vec<JournalFile>> {
    let directory = journal_directory(state_root);
    let metadata = observe_journal_entry(std::fs::symlink_metadata(&directory))
        .map_err(|error| io_error("inspect workspace operation journal", error))?;
    let Some(metadata) = metadata else {
        return Ok(Vec::new());
    };
    if !workspace_journal_directory(metadata.is_dir(), metadata.file_type().is_symlink()) {
        return Err(corrupt("workspace operation journal is not a real directory"));
    }

    let mut files = Vec::new();
    let entries = std::fs::read_dir(&directory)
        .map_err(|error| io_error("list workspace operation journal", error))?;
    for entry in entries {
        if !workspace_journal_entry_bound(files.len()) {
            return Err(corrupt(
                "workspace operation journal contains too many entries",
            ));
        }
        let entry = entry.map_err(|error| io_error("read workspace journal entry", error))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| corrupt("workspace operation journal filename is not UTF-8"))?;
        let kind = classify_name(&name)?;
        let path = entry.path();
        let record = read_record(&path)?
            .ok_or_else(|| corrupt("workspace operation journal entry disappeared"))?;
        files.push(JournalFile { path, record, kind });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

/// Reconcile durable replacement files only after the caller validates every record.
pub(super) fn reconcile(files: Vec<JournalFile>) -> Result<Vec<JournalFile>> {
    let mut canonical = BTreeMap::<PathBuf, JournalFile>::new();
    let mut temporary = BTreeMap::<PathBuf, Vec<JournalFile>>::new();
    for file in files {
        let directory = file
            .path
            .parent()
            .ok_or_else(|| corrupt("workspace journal entry has no parent"))?;
        let target = canonical_path(directory, &file.record.operation_id);
        match file.kind {
            FileKind::Canonical => {
                if file.path != target {
                    return Err(corrupt(
                        "workspace journal filename is not canonical for its operation",
                    ));
                }
                if canonical.insert(target, file).is_some() {
                    return Err(corrupt("workspace journal operation is duplicated"));
                }
            }
            FileKind::Temporary => temporary.entry(target).or_default().push(file),
        }
    }

    for (target, mut replacements) in temporary {
        let current = canonical
            .get_mut(&target)
            .ok_or_else(|| corrupt("workspace journal replacement has no canonical record"))?;
        if replacements.iter().any(|candidate| {
            candidate.record.status == Status::Started
                || !same_operation(&candidate.record, &current.record)
        }) {
            return Err(corrupt(
                "workspace journal replacement does not follow its canonical record",
            ));
        }
        let replacement = replacements
            .pop()
            .expect("a temporary journal group is non-empty");
        if replacements
            .iter()
            .any(|candidate| candidate.record != replacement.record)
        {
            return Err(corrupt(
                "workspace journal has conflicting durable replacements",
            ));
        }

        if current.record.status == Status::Started {
            crate::fs_durability::rename(&replacement.path, &target)
                .map_err(|error| io_error("recover workspace journal replacement", error))?;
            current.record = replacement.record;
        } else if current.record != replacement.record {
            return Err(corrupt(
                "workspace journal terminal record conflicts with a replacement",
            ));
        } else {
            remove_temporary(&replacement.path)?;
        }
        for stale in replacements {
            remove_temporary(&stale.path)?;
        }
    }
    Ok(canonical.into_values().collect())
}

fn same_operation(left: &Record, right: &Record) -> bool {
    left.version == right.version
        && left.sandbox_id == right.sandbox_id
        && left.workspace_id == right.workspace_id
        && left.operation_id == right.operation_id
        && left.request_sha256 == right.request_sha256
        && left.kind == right.kind
        && left.request == right.request
}

// formal: core — Decode a record from the bounded bytes at the supplied path. | workspace_journal_rules::workspace_journal_file
pub(super) fn read_record(path: &Path) -> Result<Option<Record>> {
    let Some(bytes) = read_bytes(path)? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| corrupt(&format!("decode workspace operation journal: {error}")))
}

// formal: core — Read the exact derived operation path only inside an observed journal directory. | workspace_journal_rules::workspace_journal_directory
pub(super) fn read_canonical(state_root: &Path, operation: &str) -> Result<Option<Record>> {
    let directory = journal_directory(state_root);
    match observe_journal_entry(std::fs::symlink_metadata(&directory))
        .map_err(|error| io_error("inspect workspace operation journal", error))?
    {
        Some(metadata)
            if workspace_journal_directory(metadata.is_dir(), metadata.file_type().is_symlink()) =>
        {
            read_record(&canonical_path(&directory, operation))
        }
        Some(_) => Err(corrupt(
            "workspace operation journal is not a real directory",
        )),
        None => Ok(None),
    }
}

// formal: core — Read a bounded regular file without following links and reject growth. | workspace_journal_rules::workspace_journal_file
pub(super) fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    let Some(mut file) = observe_journal_entry(open_no_follow(path))
        .map_err(|error| io_error("open workspace operation journal entry", error))?
    else {
        return Ok(None);
    };
    let metadata = file
        .metadata()
        .map_err(|error| io_error("inspect workspace journal entry handle", error))?;
    if !workspace_journal_file(metadata.is_file(), metadata.len()) {
        return Err(corrupt("workspace journal entry is unsafe or oversized"));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    (&mut file)
        .take(MAX_JOURNAL_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error("read workspace operation journal entry", error))?;
    if !workspace_journal_bytes(bytes.len() as u64) {
        return Err(corrupt("workspace journal entry is unsafe or oversized"));
    }
    Ok(Some(bytes))
}

#[cfg(test)]
pub(super) fn persist_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = prepare_parent(path)?;
    let mut file = match OpenOptions::new().create_new(true).write(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(RuntimeError::rejected(
                "workspace_journal_raced",
                "workspace operation journal was created concurrently",
            ))
        }
        Err(error) => return Err(io_error("create workspace operation journal", error)),
    };
    if let Err(error) = durable_write(&mut file, bytes) {
        drop(file);
        let _ = crate::fs_durability::remove_file(path);
        return Err(error);
    }
    crate::fs_durability::sync_directory(&parent)
        .map_err(|error| io_error("sync workspace operation journal directory", error))
}

// formal: core — Apply the checked publication action after writing the temporary file. | workspace_journal_rules::workspace_journal_commit
pub(super) fn persist_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let _parent = prepare_parent(path)?;
    let temporary = temporary_path(path)?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|error| io_error("create workspace journal temporary file", error))?;
    let action = workspace_journal_commit(durable_write(&mut file, bytes));
    drop(file);
    match action {
        WorkspaceJournalCommit::Rename => crate::fs_durability::rename(&temporary, path)
            .map_err(|error| io_error("commit workspace operation journal", error)),
        WorkspaceJournalCommit::RemoveAndReport(error) => {
            let _ = crate::fs_durability::remove_file(&temporary);
            Err(error)
        }
    }
}

// formal: core — Prepare the supplied parent and check its directory entry after creation. | workspace_journal_rules::workspace_journal_directory
fn prepare_parent(path: &Path) -> Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| corrupt("workspace operation journal path has no parent"))?;
    crate::fs_durability::create_dir_all(parent)
        .map_err(|error| io_error("create workspace operation journal", error))?;
    let metadata = std::fs::symlink_metadata(parent)
        .map_err(|error| io_error("inspect workspace operation journal directory", error))?;
    if !workspace_journal_directory(metadata.is_dir(), metadata.file_type().is_symlink()) {
        return Err(corrupt("workspace journal path is not a real directory"));
    }
    Ok(parent.to_path_buf())
}

// formal: no decision — Write the supplied bytes and sync the same handle.
fn durable_write(file: &mut File, bytes: &[u8]) -> Result<()> {
    file.write_all(bytes)
        .map_err(|error| io_error("write workspace operation journal", error))?;
    file.sync_all()
        .map_err(|error| io_error("sync workspace operation journal", error))
}

// formal: no decision — Open the supplied file with the platform's fixed read flags.
fn open_no_follow(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options.open(path)
}

// formal: core — Convert the filename bytes and preserve the journal format refusal. | workspace_journal_rules::workspace_journal_name
fn classify_name(name: &str) -> Result<WorkspaceJournalFile> {
    workspace_journal_name(name.as_bytes())
        .ok_or_else(|| corrupt("workspace operation journal contains an unknown file"))
}

// formal: core — Check the observed parent and UTF-8 stem before allocating a temporary name. | workspace_journal_rules::workspace_journal_path_parts
fn temporary_path(path: &Path) -> Result<PathBuf> {
    let parent = path.parent();
    let stem = path.file_stem().and_then(|value| value.to_str());
    let (parent, stem) = match workspace_journal_path_parts(parent, stem) {
        WorkspaceJournalPathParts::Ready(parent, stem) => (parent, stem),
        WorkspaceJournalPathParts::MissingParent => {
            return Err(corrupt("workspace operation journal path has no parent"));
        }
        WorkspaceJournalPathParts::InvalidStem => {
            return Err(corrupt("workspace operation journal filename is invalid"));
        }
    };
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    Ok(parent.join(format!(
        "{TEMP_PREFIX}{stem}-{}-{sequence}{TEMP_SUFFIX}",
        std::process::id()
    )))
}

// formal: no decision — Remove the supplied path and attach the fixed I/O context.
fn remove_temporary(path: &Path) -> Result<()> {
    crate::fs_durability::remove_file(path)
        .map_err(|error| io_error("remove recovered workspace journal replacement", error))
}

// formal: no decision — Join the supplied state root and the fixed journal directory.
fn journal_directory(state_root: &Path) -> PathBuf {
    state_root.join("workspace-operations")
}

// formal: no decision — Forward the journal directory and supplied operation ID.
pub(super) fn journal_path(state_root: &Path, operation_id: &str) -> PathBuf {
    canonical_path(&journal_directory(state_root), operation_id)
}

// formal: no decision — Format the operation digest and join it to the supplied directory.
fn canonical_path(directory: &Path, operation_id: &str) -> PathBuf {
    let digest = Sha256::digest(operation_id.as_bytes());
    let name = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    directory.join(format!("{name}.json"))
}

#[cfg(test)]
#[test]
fn shared_move_missing_entry_and_failed_probe_have_distinct_receipt_effects() {
    let home = std::env::temp_dir().join(format!("journal-probe-{}", uuid::Uuid::new_v4()));
    let root = home.join(".trash");
    std::fs::create_dir_all(&root).unwrap();
    let statement = SharedMove {
        relative: PathBuf::from("source"),
        workspace: None,
        operation: "move".into(),
        identity: (1, 2),
    };
    statement.persist(&root).unwrap();
    let receipt = statement.record(&root).unwrap();
    let private = statement.private(&root).unwrap();
    let before = std::fs::read(&receipt).unwrap();
    let refusal = recover_shared_move_with_probe(&home, &root, &receipt, |path| {
        assert_eq!(path, private);
        Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "probe denied"))
    }).unwrap_err();
    assert_eq!(refusal.code, "workspace_trash_unavailable");
    assert_eq!(refusal.detail, "probe denied");
    assert_eq!(std::fs::read(&receipt).unwrap(), before);

    recover_shared_move(&home, &root, &receipt).unwrap();
    assert_eq!(
        std::fs::symlink_metadata(&receipt).unwrap_err().kind(),
        std::io::ErrorKind::NotFound,
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[cfg(test)]
#[test]
fn journal_readers_keep_native_errors_distinct_from_absence() {
    let root = std::env::temp_dir().join(format!("journal-read-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    assert!(read_canonical(&root, "prepare").unwrap().is_none());
    assert!(read_bytes(&root.join("missing")).unwrap().is_none());

    let occupied = root.join("occupied");
    std::fs::write(&occupied, b"file").unwrap();
    let canonical = read_canonical(&occupied, "prepare").unwrap_err();
    assert_eq!(canonical.code, "workspace_journal_io_failed");
    assert!(canonical.detail.starts_with("inspect workspace operation journal:"));
    let entry = read_bytes(&occupied.join("entry")).unwrap_err();
    assert_eq!(entry.code, "workspace_journal_io_failed");
    assert!(entry.detail.starts_with("open workspace operation journal entry:"));
    let observed = observe_journal_entry(std::fs::symlink_metadata(occupied.join("entry")))
        .unwrap_err();
    assert_eq!(observed.kind(), std::io::ErrorKind::NotADirectory);
    std::fs::remove_dir_all(root).unwrap();
}

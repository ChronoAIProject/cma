use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Read as _;
#[cfg(test)]
use std::io::Write as _;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use super::{corrupt, io_error, projected_status, Record, Subject, MAX_JOURNAL_BYTES};
#[cfg(test)]
use super::Status;
use cma_runtime::journal_recovery::{
    digest_name, journal_extent, journal_handle, scratch_name, synchronize_process, terminal_barrier,
    terminal_replacement,
};
use cma_runtime::mutation_subject::{mutation_subject_operation, same_ordinary_mutation_subject};
use crate::failure::Result;
#[cfg(test)]
use crate::failure::RuntimeError;

#[cfg(test)]
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);
#[cfg(test)]
const TEMP_PREFIX: &str = ".mutation-journal-";
#[cfg(test)]
const TEMP_SUFFIX: &str = ".tmp";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Canonical,
    Temporary,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadMode {
    #[cfg(test)]
    Inventory,
    #[cfg(test)]
    Recover,
    PublishedProcesses,
}

pub(super) struct JournalFile {
    pub path: PathBuf,
    pub record: Record,
    kind: FileKind,
}

pub(super) fn scan(
    state_root: &Path,
    budget: &mut crate::mutation_recovery::ScanBudget,
) -> Result<Vec<JournalFile>> {
    let directory = journal_directory(state_root);
    match std::fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error("inspect runtime mutation journal", error)),
        Ok(metadata) if cma_runtime::journal_recovery::journal_directory(
            metadata.is_dir(),
            metadata.file_type().is_symlink(),
        ) => {}
        Ok(_) => return Err(corrupt("runtime mutation journal is not a real directory")),
    }

    let mut files = Vec::new();
    let entries = std::fs::read_dir(&directory)
        .map_err(|error| io_error("list runtime mutation journal", error))?;
    for entry in entries {
        budget.entry()?;
        let entry = entry.map_err(|error| io_error("read runtime mutation entry", error))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| corrupt("runtime mutation journal filename is not UTF-8"))?;
        let kind = classify_name(&name)?;
        let path = entry.path();
        let record = read_record(&path)?
            .ok_or_else(|| corrupt("runtime mutation journal entry disappeared"))?;
        files.push(JournalFile { path, record, kind });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

pub(super) fn reconcile(files: Vec<JournalFile>, mode: ReadMode) -> Result<Vec<JournalFile>> {
    let mut canonical = BTreeMap::<PathBuf, JournalFile>::new();
    let mut temporary = BTreeMap::<PathBuf, Vec<JournalFile>>::new();
    for file in files {
        let directory = file
            .path
            .parent()
            .ok_or_else(|| corrupt("runtime mutation journal entry has no parent"))?;
        let target = canonical_path(directory, &file.record.operation_id);
        match file.kind {
            FileKind::Canonical => {
                if file.path != target {
                    return Err(corrupt(
                        "runtime mutation journal filename is not canonical",
                    ));
                }
                if canonical.insert(target, file).is_some() {
                    return Err(corrupt("runtime mutation journal operation is duplicated"));
                }
            }
            FileKind::Temporary => temporary.entry(target).or_default().push(file),
        }
    }

    for (target, replacements) in &temporary {
        let current = canonical
            .get(target)
            .ok_or_else(|| corrupt("runtime mutation replacement has no canonical record"))?;
        for candidate in replacements {
            validate_replacement(&current.record, &candidate.record)?;
        }
        let replacement = replacements
            .last()
            .expect("a temporary runtime mutation group is non-empty");
        if replacements
            .iter()
            .any(|candidate| candidate.record != replacement.record)
        {
            return Err(corrupt(
                "runtime mutation journal has conflicting replacements",
            ));
        }

        if terminal_barrier(projected_status(current.record.status)) && current.record != replacement.record {
            return Err(corrupt(
                "runtime mutation terminal record conflicts with a replacement",
            ));
        }
    }
    match mode {
        ReadMode::PublishedProcesses => {
            // A pending replacement cannot prove that a historical writer stopped.
            for current in canonical.values() {
                if synchronize_process(mutation_subject_operation(
                    current.record.subject.observed(),
                )) {
                    sync_terminal(&current.path, &current.record)?;
                }
            }
        }
        #[cfg(test)]
        ReadMode::Inventory | ReadMode::Recover => {
            finish_reconciliation(&mut canonical, temporary, mode == ReadMode::Recover)?;
        }
    }
    Ok(canonical.into_values().collect())
}

#[cfg(test)]
fn finish_reconciliation(
    canonical: &mut BTreeMap<PathBuf, JournalFile>,
    temporary: BTreeMap<PathBuf, Vec<JournalFile>>,
    apply: bool,
) -> Result<()> {
    if apply {
        for current in canonical.values() {
            sync_terminal(&current.path, &current.record)?;
        }
    }

    for (target, mut replacements) in temporary {
        let current = canonical
            .get_mut(&target)
            .expect("replacement canonical record was validated");
        let replacement = replacements
            .pop()
            .expect("a temporary runtime mutation group is non-empty");
        if current.record.status == Status::Started {
            if apply {
                sync_file(&replacement.path)?;
                RecoveryIo::Rename(&replacement.path, &target)
                    .run()
                    .map_err(|error| io_error("recover runtime mutation replacement", error))?;
                sync_parent(&target)?;
            }
            current.record = replacement.record;
        } else if apply {
            remove_temporary(&replacement.path)?;
        }
        if apply {
            for stale in replacements {
                remove_temporary(&stale.path)?;
            }
        }
    }
    Ok(())
}

// formal: no decision — Borrow the complete stable journal header in order.
fn header(record: &Record) -> (u32, &str, Option<u64>, &str, &str, &str) {
    (
        record.version,
        &record.sandbox_id,
        record.runtime_generation,
        &record.operation_id,
        &record.request_sha256,
        &record.payload_sha256,
    )
}

pub(super) fn validate_replacement(current: &Record, candidate: &Record) -> Result<()> {
    let valid = terminal_replacement(
        projected_status(candidate.status),
        header(current),
        header(candidate),
    ) && match (&current.subject, &candidate.subject) {
        (Subject::InstallAgentSkill { request: a }, Subject::InstallAgentSkill { request: b }) => a == b,
        (a, b) => same_ordinary_mutation_subject(a.observed(), b.observed()),
    };
    if !valid {
        return Err(corrupt(
            "runtime mutation replacement does not follow its canonical record",
        ));
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn has_replacements(state_root: &Path, count: &mut usize, limit: usize) -> Result<bool> {
    let directory = journal_directory(state_root);
    match std::fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(io_error("inspect runtime mutation journal", error)),
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => return Err(corrupt("runtime mutation journal is not a real directory")),
    }
    for entry in std::fs::read_dir(directory)
        .map_err(|error| io_error("list runtime mutation journal", error))?
    {
        if *count == limit {
            return Err(crate::mutation_capacity::exhausted());
        }
        *count += 1;
        let name = entry
            .map_err(|error| io_error("read runtime mutation entry", error))?
            .file_name()
            .into_string()
            .map_err(|_| corrupt("runtime mutation journal filename is not UTF-8"))?;
        if classify_name(&name)? == FileKind::Temporary {
            return Ok(true);
        }
    }
    Ok(false)
}

// formal: core — Inspect the held handle and bound the actual read before decoding JSON. | journal_recovery::journal_handle
pub(super) fn read_record(path: &Path) -> Result<Option<Record>> {
    let mut file = match open_no_follow(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error("open runtime mutation journal entry", error)),
    };
    let metadata = file
        .metadata()
        .map_err(|error| io_error("inspect runtime mutation journal handle", error))?;
    if !journal_handle(metadata.is_file(), metadata.len()) {
        return Err(corrupt(
            "runtime mutation journal entry is unsafe or oversized",
        ));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    (&mut file)
        .take(MAX_JOURNAL_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error("read runtime mutation journal entry", error))?;
    if !journal_extent(bytes.len() as u64) {
        return Err(corrupt(
            "runtime mutation journal entry is unsafe or oversized",
        ));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| corrupt(&format!("decode runtime mutation journal: {error}")))
}

#[cfg(test)]
pub(super) fn persist_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = prepare_parent(path)?;
    let mut file = match OpenOptions::new().create_new(true).write(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(RuntimeError::rejected(
                "mutation_journal_raced",
                "runtime mutation journal was created concurrently",
            ));
        }
        Err(error) => return Err(io_error("create runtime mutation journal", error)),
    };
    if let Err(error) = durable_write(&mut file, bytes) {
        drop(file);
        let _ = crate::fs_durability::remove_file(path);
        return Err(error);
    }
    crate::fs_durability::sync_directory(&parent)
        .map_err(|error| io_error("sync runtime mutation journal directory", error))
}

#[cfg(test)]
pub(super) fn persist_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let _parent = prepare_parent(path)?;
    let temporary = temporary_path(path)?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|error| io_error("create runtime mutation temporary file", error))?;
    if let Err(error) = durable_write(&mut file, bytes) {
        drop(file);
        let _ = crate::fs_durability::remove_file(&temporary);
        return Err(error);
    }
    drop(file);
    crate::fs_durability::rename(&temporary, path)
        .map_err(|error| io_error("commit runtime mutation journal", error))
}

#[cfg(test)]
fn prepare_parent(path: &Path) -> Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| corrupt("runtime mutation journal path has no parent"))?;
    crate::fs_durability::create_dir_all(parent)
        .map_err(|error| io_error("create runtime mutation journal", error))?;
    let metadata = std::fs::symlink_metadata(parent)
        .map_err(|error| io_error("inspect runtime mutation journal directory", error))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(corrupt(
            "runtime mutation journal path is not a real directory",
        ));
    }
    Ok(parent.to_path_buf())
}

#[cfg(test)]
fn durable_write(file: &mut File, bytes: &[u8]) -> Result<()> {
    file.write_all(bytes)
        .map_err(|error| io_error("write runtime mutation journal", error))?;
    file.sync_all()
        .map_err(|error| io_error("sync runtime mutation journal", error))
}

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

// formal: core — Classify the observed UTF-8 filename by its canonical or temporary byte grammar. | journal_recovery::digest_name
fn classify_name(name: &str) -> Result<FileKind> {
    if digest_name(name.as_bytes()) {
        return Ok(FileKind::Canonical);
    }
    if scratch_name(name.as_bytes()) {
        Ok(FileKind::Temporary)
    } else {
        Err(corrupt("runtime mutation journal contains an unknown file"))
    }
}

#[cfg(test)]
fn temporary_path(path: &Path) -> Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| corrupt("runtime mutation journal path has no parent"))?;
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| corrupt("runtime mutation journal filename is invalid"))?;
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    Ok(parent.join(format!(
        "{TEMP_PREFIX}{stem}-{}-{sequence}{TEMP_SUFFIX}",
        std::process::id()
    )))
}

#[cfg(test)]
fn remove_temporary(path: &Path) -> Result<()> {
    RecoveryIo::Remove(path)
        .run()
        .map_err(|error| io_error("remove recovered runtime mutation replacement", error))
}

// formal: core — Sync the canonical file and then its parent for a terminal status. | journal_recovery::terminal_barrier
pub(super) fn sync_terminal(path: &Path, record: &Record) -> Result<()> {
    if terminal_barrier(projected_status(record.status)) {
        sync_file(path)?;
        sync_parent(path)?;
    }
    Ok(())
}

fn sync_file(path: &Path) -> Result<()> {
    RecoveryIo::SyncFile(path)
        .run()
        .map_err(|error| io_error("sync recovered runtime mutation file", error))
}

fn sync_parent(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| corrupt("runtime mutation journal entry has no parent"))?;
    RecoveryIo::SyncDirectory(parent)
        .run()
        .map_err(|error| io_error("sync recovered runtime mutation directory", error))
}

#[derive(Debug, Clone, Copy)]
pub(super) enum RecoveryIo<'a> {
    SyncFile(&'a Path),
    #[cfg(test)]
    Rename(&'a Path, &'a Path),
    SyncDirectory(&'a Path),
    #[cfg(test)]
    Remove(&'a Path),
}

impl RecoveryIo<'_> {
    fn run(self) -> std::io::Result<()> {
        #[cfg(test)]
        super::tests::durability::before_io(self)?;
        match self {
            Self::SyncFile(path) => crate::fs_durability::sync_file(path),
            // Recovery only promotes within the validated journal directory.
            // Keep rename and its barrier separate so a failed barrier is retryable.
            #[cfg(test)]
            Self::Rename(source, target) => std::fs::rename(source, target),
            Self::SyncDirectory(path) => crate::fs_durability::sync_directory(path),
            #[cfg(test)]
            Self::Remove(path) => crate::fs_durability::remove_file(path),
        }?;
        #[cfg(test)]
        super::tests::durability::after_io(self);
        Ok(())
    }
}

fn journal_directory(state_root: &Path) -> PathBuf {
    state_root.join("runtime-mutations")
}

pub(super) fn journal_path(state_root: &Path, operation_id: &str) -> PathBuf {
    canonical_path(&journal_directory(state_root), operation_id)
}

fn canonical_path(directory: &Path, operation_id: &str) -> PathBuf {
    let digest = Sha256::digest(operation_id.as_bytes());
    let name = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    directory.join(format!("{name}.json"))
}

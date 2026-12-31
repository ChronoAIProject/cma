//! Bounded format metadata I/O. All publication happens under the outer lock.
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use cma_runtime::ledger_format_io_rules::{
    format_ancestor, format_creation, format_directory_read, format_file_metadata,
    format_path_state, format_payload_size, format_read_probe, lock_operation, writer_lock_size,
    FormatCreation, FormatDirectoryRead, FormatPathObservation, FormatPathState, MetadataHold,
};

use super::hold_at;
use crate::failure::{Result, RuntimeError};

// Log only bounded classifications. Error Display can contain paths or caller
// payloads, and these diagnostics must never change the legacy wire failure.
// formal: no decision — Record observed syscall fields and return the original hold response.
fn io_error(
    predicate: &'static str,
    operation: &'static str,
    error: &std::io::Error,
) -> RuntimeError {
    tracing::error!(
        predicate,
        operation,
        error_kind = ?error.kind(),
        raw_os_error = ?error.raw_os_error(),
        "runtime mutation ledger format requires verification"
    );
    super::hold()
}

// formal: no decision — Log observed metadata fields and the supplied refusal without changing it.
fn metadata_error(
    predicate: &'static str,
    operation: &'static str,
    metadata: &std::fs::Metadata,
) -> RuntimeError {
    tracing::error!(
        predicate,
        operation,
        mode_octal = %format_args!("{:04o}", metadata.mode() & 0o7777),
        group_other_bits = metadata.mode() & 0o077,
        required_group_other_bits = 0_u32,
        owner_read = metadata.mode() & 0o400 != 0,
        owner_write = metadata.mode() & 0o200 != 0,
        regular_file = metadata.is_file(),
        single_link = metadata.nlink() == 1,
        effective_owner = metadata.uid() == unsafe { libc::geteuid() },
        within_size_bound = metadata.len() <= 8192,
        "runtime mutation ledger format requires verification"
    );
    super::hold()
}

// formal: core — Preserve the observed NotFound, found and syscall failure dispositions. | ledger_format_io_rules::format_path_state
pub(crate) fn exists(path: &Path) -> Result<bool> {
    let result = std::fs::symlink_metadata(path);
    let observation = match &result {
        Ok(_) => FormatPathObservation::Found,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            FormatPathObservation::NotFound
        }
        Err(_) => FormatPathObservation::Failed,
    };
    match format_path_state(observation) {
        FormatPathState::Present => Ok(true),
        FormatPathState::Absent => Ok(false),
        FormatPathState::Hold => result
            .map(|_| true)
            .map_err(|error| io_error("io.path_metadata", "path_metadata", &error)),
    }
}

// formal: core — Verify the same lexically supplied ancestors using observed directory kinds. | ledger_format_io_rules::format_ancestor
pub(crate) fn directories(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor)
            .map_err(|error| io_error("io.ancestor_metadata", "ancestor_metadata", &error))?;
        format_ancestor(metadata.is_dir(), ancestor)
            .ok_or_else(|| hold_at("io.ancestor_directory"))?;
    }
    Ok(())
}

// formal: core — Apply the first refused metadata predicate to the already-open file. | ledger_format_io_rules::format_file_metadata
fn open(path: &Path, create: bool, operation: &'static str) -> Result<File> {
    directories(path.parent().ok_or_else(|| hold_at("io.parent"))?)?;
    let file = OpenOptions::new()
        .read(true)
        .write(create)
        .create_new(create)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| io_error("io.open", operation, &error))?;
    let metadata = file
        .metadata()
        .map_err(|error| io_error("io.file_metadata", operation, &error))?;
    if let Some(refusal) = format_file_metadata(
        metadata.is_file(),
        metadata.nlink(),
        metadata.mode(),
        metadata.uid(),
        unsafe { libc::geteuid() },
        metadata.len(),
    ) {
        let predicate = match refusal {
            MetadataHold::RegularFile => "io.regular_file",
            MetadataHold::SingleLink => "io.single_link",
            MetadataHold::PrivateMode => "io.private_mode",
            MetadataHold::EffectiveOwner => "io.effective_owner",
            MetadataHold::Size => "io.metadata_size",
        };
        return Err(metadata_error(predicate, operation, &metadata));
    }
    Ok(file)
}

// formal: core — Read through one byte beyond the accepted limit and apply the exact payload bound. | ledger_format_io_rules::format_payload_size
pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path, false, "read_existing")?
        .take(format_read_probe())
        .read_to_end(&mut bytes)
        .map_err(|error| io_error("io.read", "read_existing", &error))?;
    if !format_payload_size(bytes.len()) {
        return Err(hold_at("io.read_bound"));
    }
    Ok(bytes)
}

// formal: core — Enforce the exact byte bound before exclusive creation and sync the file and parent in order. | ledger_format_io_rules::format_payload_size
pub(super) fn create(path: &Path, bytes: &[u8]) -> Result<()> {
    if !format_payload_size(bytes.len()) {
        return Err(hold_at("io.write_bound"));
    }
    let mut file = open(path, true, "exclusive_create")?;
    file.write_all(bytes)
        .map_err(|error| io_error("io.write", "exclusive_create", &error))?;
    file.sync_all()
        .map_err(|error| io_error("io.file_sync", "exclusive_create", &error))?;
    crate::fs_durability::sync_parent(path)
        .map_err(|error| io_error("io.parent_sync", "exclusive_create", &error))
}

// formal: core — Apply the selected lock mode and require an empty payload before attempting exclusivity. | ledger_format_io_rules::writer_lock_size
pub(super) fn lock(path: &Path, create: bool) -> Result<File> {
    let (operation, exclusive) = lock_operation(create);
    let file = open(path, exclusive, operation)?;
    let length = file
        .metadata()
        .map_err(|error| io_error("io.lock_metadata", operation, &error))?
        .len();
    if !writer_lock_size(length) {
        return Err(hold_at("io.lock_empty"));
    }
    file.try_lock()
        .map_err(|error| lock_error(error, operation))?;
    file.sync_all()
        .map_err(|error| io_error("io.lock_sync", operation, &error))?;
    crate::fs_durability::sync_parent(path)
        .map_err(|error| io_error("io.parent_sync", operation, &error))?;
    Ok(file)
}

// formal: no decision — Map the foreign TryLockError variant to its original diagnostic and common wire refusal.
fn lock_error(error: std::fs::TryLockError, operation: &'static str) -> RuntimeError {
    match error {
        std::fs::TryLockError::WouldBlock => tracing::error!(
            predicate = "io.writer_lock_busy",
            operation,
            "runtime mutation ledger writer lock refused"
        ),
        std::fs::TryLockError::Error(error) => tracing::error!(
            predicate = "io.writer_lock_syscall", operation,
            error_kind = ?error.kind(), raw_os_error = ?error.raw_os_error(),
            "runtime mutation ledger writer lock refused"),
    }
    RuntimeError::rejected(
        "mutation_ledger_writer_held",
        "runtime mutation ledger has another writer",
    )
}

// formal: core — An absent directory is empty. Inspect entries only after validating the existing path. | ledger_format_io_rules::format_directory_read
pub(super) fn empty(path: &Path) -> Result<bool> {
    let FormatDirectoryRead::Inspect(path) = format_directory_read(exists(path)?, path) else {
        return Ok(true);
    };
    directories(path)?;
    Ok(std::fs::read_dir(path)
        .map_err(|error| io_error("io.directory_inventory", "directory_inventory", &error))?
        .next()
        .is_none())
}

// formal: core — Ascend through missing paths and verify the selected existing ancestor before creating directories. | ledger_format_io_rules::format_creation
pub(super) fn make_directory(path: &Path) -> Result<()> {
    let mut parent = path;
    loop {
        match format_creation(exists(parent)?, parent) {
            FormatCreation::Verify(ancestor) => {
                directories(ancestor)?;
                break;
            }
            FormatCreation::Ascend => {
                parent = parent
                    .parent()
                    .ok_or_else(|| hold_at("io.creation_parent"))?;
            }
        }
    }
    crate::fs_durability::create_dir_all(path)
        .map_err(|error| io_error("io.create_directory", "create_directory", &error))?;
    directories(path)
}

#[cfg(test)]
#[path = "io_diagnostics_tests.rs"]
mod diagnostics_tests;

#[cfg(test)]
#[path = "io_recovery_diagnostics_tests.rs"]
mod recovery_diagnostics_tests;

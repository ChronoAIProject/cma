use std::fs::{File, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use cma_runtime::ledger_format_io_rules::{format_ancestor, writer_lock_size};
use cma_runtime::ledger_inspection_rules::{closed_inspection_metadata, InspectionMetadataHold};
use cma_runtime::ledger_publication::publication_entry;
use cma_runtime::ledger_store_paths::store_preparation;

use crate::failure::Result;

use super::{diagnostics, invalid, storage_error};

// formal: core — Apply the original creation mode and validate private store, writer and file inventory in order. | ledger_store_paths::store_preparation
pub(super) fn prepare(directory: &Path, create: bool) -> Result<File> {
    let (operation, skip, create) = store_preparation(create);
    for ancestor in directory.ancestors().skip(skip) {
        let metadata = std::fs::symlink_metadata(ancestor).map_err(|error| {
            diagnostics::io(
                "storage.paths.ancestor_metadata",
                operation,
                "store_ancestor",
                &error,
                storage_error,
            )
        })?;
        if format_ancestor(metadata.is_dir(), ancestor).is_none() {
            return Err(diagnostics::metadata(
                "storage.paths.ancestor_directory",
                operation,
                "store_ancestor",
                &metadata,
            ));
        }
    }
    if create {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .map_err(|error| {
                diagnostics::io(
                    "storage.paths.create_directory",
                    operation,
                    "store_directory",
                    &error,
                    storage_error,
                )
            })?;
        crate::fs_durability::sync_directory(directory.parent().ok_or_else(invalid)?).map_err(
            |error| {
                diagnostics::io(
                    "storage.paths.parent_sync",
                    operation,
                    "store_parent",
                    &error,
                    storage_error,
                )
            },
        )?;
    }
    let metadata = std::fs::symlink_metadata(directory).map_err(|error| {
        diagnostics::io(
            "storage.paths.directory_metadata",
            operation,
            "store_directory",
            &error,
            storage_error,
        )
    })?;
    if let Some(refusal) = closed_inspection_metadata(
        0,
        metadata.is_dir(),
        metadata.is_file(),
        metadata.nlink(),
        metadata.mode(),
        metadata.uid(),
        unsafe { libc::geteuid() },
    ) {
        let predicate = match refusal {
            InspectionMetadataHold::Directory
            | InspectionMetadataHold::File
            | InspectionMetadataHold::LinkCount => "storage.paths.directory_type",
            InspectionMetadataHold::Mode => "storage.paths.private_mode",
            InspectionMetadataHold::Owner => "storage.paths.effective_owner",
        };
        return Err(diagnostics::metadata(
            predicate,
            operation,
            "store_directory",
            &metadata,
        ));
    }
    let lock = open_file(&directory.join("writer.lock"), create)?;
    let lock_length = lock
        .metadata()
        .map_err(|error| {
            diagnostics::io(
                "storage.paths.lock_metadata",
                operation,
                "writer_lock",
                &error,
                storage_error,
            )
        })?
        .len();
    if !writer_lock_size(lock_length) {
        return Err(diagnostics::predicate(
            "storage.paths.lock_empty",
            operation,
            "writer_lock",
            invalid,
        ));
    }
    lock.try_lock()
        .map_err(|error| lock_error(error, operation))?;
    let database = open_file(&directory.join("ledger.sqlite3"), create)?;
    if create {
        database.sync_all().map_err(|error| {
            diagnostics::io(
                "storage.paths.database_sync",
                operation,
                "database",
                &error,
                storage_error,
            )
        })?;
        crate::fs_durability::sync_directory(directory).map_err(|error| {
            diagnostics::io(
                "storage.paths.directory_sync",
                operation,
                "store_directory",
                &error,
                storage_error,
            )
        })?;
    }
    // Refuse a symlink or nonregular journal before SQLite may recover it.
    let journal = directory.join("ledger.sqlite3-journal");
    match std::fs::symlink_metadata(&journal) {
        Ok(_) => {
            open_file(&journal, false)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(diagnostics::io(
                "storage.paths.journal_metadata",
                operation,
                "rollback_journal",
                &error,
                storage_error,
            ))
        }
    }
    for entry in std::fs::read_dir(directory).map_err(|error| {
        diagnostics::io(
            "storage.paths.inventory",
            operation,
            "store_directory",
            &error,
            storage_error,
        )
    })? {
        let entry = entry.map_err(|error| {
            diagnostics::io(
                "storage.paths.inventory_entry",
                operation,
                "store_directory",
                &error,
                storage_error,
            )
        })?;
        if !publication_entry(
            entry.file_name().as_encoded_bytes(),
            &[
                "writer.lock",
                "ledger.sqlite3",
                "ledger.sqlite3-journal",
                "emergency.reserve",
            ],
        ) {
            return Err(diagnostics::predicate(
                "storage.paths.unknown_entry",
                operation,
                "store_directory",
                invalid,
            ));
        }
    }
    super::reserve::prepare(directory, create)?;
    Ok(lock)
}

// formal: no decision — Construct the existing held-writer response.
fn writer_held() -> crate::failure::RuntimeError {
    crate::failure::RuntimeError::rejected(
        "mutation_ledger_writer_held",
        "runtime mutation ledger has another writer",
    )
}

// formal: no decision — Map the observed TryLockError category to the original diagnostic and common response.
fn lock_error(
    error: std::fs::TryLockError,
    operation: &'static str,
) -> crate::failure::RuntimeError {
    match error {
        std::fs::TryLockError::WouldBlock => diagnostics::predicate(
            "storage.paths.writer_busy",
            operation,
            "writer_lock",
            writer_held,
        ),
        std::fs::TryLockError::Error(error) => diagnostics::io(
            "storage.paths.lock_syscall",
            operation,
            "writer_lock",
            &error,
            writer_held,
        ),
    }
}

// formal: core — Apply private singly linked file admission to the opened descriptor. | ledger_inspection_rules::closed_inspection_metadata
pub(super) fn open_file(path: &Path, create: bool) -> Result<File> {
    let operation = if create {
        "exclusive_create"
    } else {
        "open_existing"
    };
    let role = match path.file_name().and_then(|name| name.to_str()) {
        Some("writer.lock") => "writer_lock",
        Some("ledger.sqlite3") => "database",
        Some("ledger.sqlite3-journal") => "rollback_journal",
        Some("emergency.reserve") => "emergency_reserve",
        _ => "store_file",
    };
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(create)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| {
            diagnostics::io("storage.file.open", operation, role, &error, storage_error)
        })?;
    let metadata = file.metadata().map_err(|error| {
        diagnostics::io(
            "storage.file.metadata",
            operation,
            role,
            &error,
            storage_error,
        )
    })?;
    if let Some(refusal) = closed_inspection_metadata(
        1,
        metadata.is_dir(),
        metadata.is_file(),
        metadata.nlink(),
        metadata.mode(),
        metadata.uid(),
        unsafe { libc::geteuid() },
    ) {
        let predicate = match refusal {
            InspectionMetadataHold::Directory | InspectionMetadataHold::File => {
                "storage.file.regular_file"
            }
            InspectionMetadataHold::LinkCount => "storage.file.single_link",
            InspectionMetadataHold::Mode => "storage.file.private_mode",
            InspectionMetadataHold::Owner => "storage.file.effective_owner",
        };
        return Err(diagnostics::metadata(predicate, operation, role, &metadata));
    }
    Ok(file)
}

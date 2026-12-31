//! Inspect a closed, small fresh store without SQLite recovery or metadata writes.
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use cma_runtime::ledger_inspection_rules::{
    closed_copy_complete, closed_database_fits, closed_inspection_limits,
    closed_inspection_metadata, database_stamp_matches, DatabaseStamp, InspectionMetadataHold,
    InspectionMode,
};
use cma_runtime::ledger_selection::{guard_inode_set_matches, guard_writer_matches};
use rusqlite::{limits::Limit, Connection, OpenFlags};
use sha2::{Digest, Sha256};

use super::{diagnostics, invalid, paths, reserve, storage_error};
use crate::failure::Result;

pub(crate) struct ClosedInspection {
    inodes: [(u64, u64); 3],
    database: File,
    stamp: DatabaseStamp,
    _writer: File,
}

// formal: no decision — Project the held file's length and two timestamps.
fn read_database_stamp(database: &File) -> Result<DatabaseStamp> {
    let metadata = database.metadata().map_err(|error| {
        diagnostics::io(
            "storage.inspection.database_metadata",
            "inspect_closed",
            "database",
            &error,
            storage_error,
        )
    })?;
    Ok(DatabaseStamp {
        length: metadata.len(),
        modified: (metadata.mtime(), metadata.mtime_nsec()),
        changed: (metadata.ctime(), metadata.ctime_nsec()),
    })
}

impl ClosedInspection {
    // formal: core — Bind the observed path inodes before reading the held file's stamp. | ledger_inspection_rules::database_stamp_matches
    pub(crate) fn verify_at(&self, directory: &Path) -> Result<()> {
        if !guard_inode_set_matches(identities(directory)?, self.inodes)
            || !database_stamp_matches(&read_database_stamp(&self.database)?, &self.stamp)
        {
            return Err(diagnostics::predicate(
                "storage.inspection.identity",
                "inspect_closed",
                "store",
                invalid,
            ));
        }
        Ok(())
    }

    // formal: no decision — Hash exactly the bytes emitted by the checked copy operation.
    pub(crate) fn sha256_at(&self, directory: &Path) -> Result<String> {
        let mut digest = Sha256::new();
        self.copy_at(directory, &mut digest)?;
        Ok(format!("{:x}", digest.finalize()))
    }

    // formal: core — Require the original copied length and recheck the retained source. | ledger_inspection_rules::closed_copy_complete
    pub(super) fn copy_at(
        &self,
        directory: &Path,
        destination: &mut impl std::io::Write,
    ) -> Result<()> {
        self.verify_at(directory)?;
        let mut database = self.database.try_clone().map_err(|_| storage_error())?;
        use std::io::{Seek, SeekFrom};
        database
            .seek(SeekFrom::Start(0))
            .map_err(|_| storage_error())?;
        let bytes =
            std::io::copy(&mut database.take(self.stamp.length), destination).map_err(|error| {
                diagnostics::io(
                    "storage.inspection.copy",
                    "copy_closed_store",
                    "database",
                    &error,
                    storage_error,
                )
            })?;
        if !closed_copy_complete(bytes, &self.stamp) {
            return Err(invalid());
        }
        self.verify_at(directory)
    }
}

// formal: core — Apply the exact kind, link count, owner and mode constraints at the observed slot. | ledger_inspection_rules::closed_inspection_metadata
pub(super) fn identities(directory: &Path) -> Result<[(u64, u64); 3]> {
    for ancestor in directory.ancestors() {
        if !std::fs::symlink_metadata(ancestor)
            .map_err(|error| {
                diagnostics::io(
                    "storage.inspection.ancestor_metadata",
                    "inspect_closed",
                    "store_ancestor",
                    &error,
                    invalid,
                )
            })?
            .is_dir()
        {
            return Err(diagnostics::predicate(
                "storage.inspection.ancestor_directory",
                "inspect_closed",
                "store_ancestor",
                invalid,
            ));
        }
    }
    let mut identities = [(0, 0); 3];
    for (index, path) in [
        directory.to_owned(),
        directory.join("ledger.sqlite3"),
        directory.join("writer.lock"),
    ]
    .iter()
    .enumerate()
    {
        let role = ["store_directory", "database", "writer_lock"][index];
        let metadata = std::fs::symlink_metadata(path).map_err(|error| {
            diagnostics::io(
                "storage.inspection.path_metadata",
                "inspect_closed",
                role,
                &error,
                invalid,
            )
        })?;
        if let Some(refusal) = closed_inspection_metadata(
            index,
            metadata.is_dir(),
            metadata.is_file(),
            metadata.nlink(),
            metadata.mode(),
            metadata.uid(),
            unsafe { libc::geteuid() },
        ) {
            let predicate = match refusal {
                InspectionMetadataHold::Directory => "storage.inspection.directory_type",
                InspectionMetadataHold::File => "storage.inspection.regular_file",
                InspectionMetadataHold::LinkCount => "storage.inspection.single_link",
                InspectionMetadataHold::Mode => "storage.inspection.private_mode",
                InspectionMetadataHold::Owner => "storage.inspection.effective_owner",
            };
            return Err(diagnostics::metadata(
                predicate,
                "inspect_closed",
                role,
                &metadata,
            ));
        }
        identities[index] = (metadata.dev(), metadata.ino());
    }
    Ok(identities)
}

// formal: no decision — Inspect the fresh-store format under its existing mode.
pub(crate) fn inspect_closed(
    directory: &Path,
    inspect: impl FnOnce(&Connection) -> Result<()>,
) -> Result<ClosedInspection> {
    inspect_database(directory, InspectionMode::Fresh, inspect)
}

// formal: no decision — Inspect the retained format with the original page count.
pub(crate) fn inspect_retained(
    directory: &Path,
    pages: u32,
    inspect: impl FnOnce(&Connection) -> Result<()>,
) -> Result<ClosedInspection> {
    inspect_database(directory, InspectionMode::Retained(pages), inspect)
}

// formal: core — Bind the original observed writer and database, then run the closed SQLite inspection. | ledger_inspection_rules::closed_database_fits
fn inspect_database(
    directory: &Path,
    mode: InspectionMode,
    inspect: impl FnOnce(&Connection) -> Result<()>,
) -> Result<ClosedInspection> {
    let (max_bytes, initial) = closed_inspection_limits(mode);
    let inodes = identities(directory)?;
    // A sealed publication has no journal. An offline reader cannot apply
    // recovery to an unsealed source or bypass its journal through immutable=1.
    for (name, role) in [
        ("ledger.sqlite3-journal", "rollback_journal"),
        ("ledger.sqlite3-wal", "wal"),
        ("ledger.sqlite3-shm", "shared_memory"),
    ] {
        match std::fs::symlink_metadata(directory.join(name)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(diagnostics::predicate(
                    "storage.inspection.journal_present",
                    "inspect_closed",
                    role,
                    invalid,
                ))
            }
            Err(error) => {
                return Err(diagnostics::io(
                    "storage.inspection.journal_metadata",
                    "inspect_closed",
                    role,
                    &error,
                    invalid,
                ))
            }
        }
    }
    let lock = paths::prepare(directory, false)?;
    let metadata = lock.metadata().map_err(|error| {
        diagnostics::io(
            "storage.inspection.lock_metadata",
            "inspect_closed",
            "writer_lock",
            &error,
            invalid,
        )
    })?;
    if !guard_writer_matches(inodes, (metadata.dev(), metadata.ino())) {
        return Err(diagnostics::predicate(
            "storage.inspection.lock_identity",
            "inspect_closed",
            "writer_lock",
            invalid,
        ));
    }
    if initial {
        reserve::require(directory)?;
    }
    let database = directory.join("ledger.sqlite3");
    let file = paths::open_file(&database, false)?;
    let metadata = file.metadata().map_err(|_| storage_error())?;
    let stamp = read_database_stamp(&file)?;
    if !closed_database_fits(inodes, (metadata.dev(), metadata.ino()), &stamp, max_bytes) {
        return Err(diagnostics::predicate(
            "storage.inspection.database_size",
            "inspect_closed",
            "database",
            invalid,
        ));
    }
    let db = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(|error| diagnostics::sqlite("storage.inspection.open", &error, storage_error))?;
    db.busy_timeout(std::time::Duration::from_millis(250))
        .map_err(|error| {
            diagnostics::sqlite("storage.inspection.busy_timeout", &error, storage_error)
        })?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, super::MAX_VALUE_BYTES)
        .map_err(|error| {
            diagnostics::sqlite("storage.inspection.value_limit", &error, storage_error)
        })?;
    db.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 64 * 1024)
        .map_err(|error| {
            diagnostics::sqlite("storage.inspection.sql_limit", &error, storage_error)
        })?;
    db.pragma_update(None, "trusted_schema", false)
        .map_err(|error| {
            diagnostics::sqlite("storage.inspection.trusted_schema", &error, storage_error)
        })?;
    let integrity: String = db
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
        .map_err(|error| diagnostics::sqlite("storage.inspection.quick_check", &error, invalid))?;
    if !cma_runtime::ledger_descriptor::exact_intent_encoding(integrity.as_bytes(), b"ok") {
        return Err(diagnostics::predicate(
            "storage.inspection.integrity",
            "inspect_closed",
            "database",
            invalid,
        ));
    }
    inspect(&db)?;
    db.close().map_err(|(_, error)| {
        diagnostics::sqlite("storage.inspection.close", &error, storage_error)
    })?;
    // Bind the inspected pathname and held lock before the caller may publish.
    let proof = ClosedInspection {
        inodes,
        database: file,
        stamp,
        _writer: lock,
    };
    proof.verify_at(directory)?;
    Ok(proof)
}

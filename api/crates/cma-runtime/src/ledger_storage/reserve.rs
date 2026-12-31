//! Real allocated blocks, never a sparse logical-length promise. Once spent,
//! the reserve is not replenished automatically and new work remains held.
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use cma_runtime::ledger_store_paths::{
    storage_reserve, storage_reserve_is_full, storage_reserve_writes, RESERVE_BLOCK_BYTES,
};

use super::{diagnostics, invalid, paths, storage_error};
use crate::failure::Result;

pub(crate) use cma_runtime::ledger_store_paths::RESERVE_BYTES as BYTES;

// formal: core — Allocate the original filled reserve in exact chunks and sync it before readback. | ledger_store_paths::storage_reserve_writes
pub(super) fn prepare(directory: &Path, create: bool) -> Result<()> {
    if create {
        let mut file = paths::open_file(&directory.join("emergency.reserve"), true)?;
        // Writes, unlike set_len(), allocate actual storage on supported filesystems.
        let (fill, count) = storage_reserve_writes();
        let block = [fill; RESERVE_BLOCK_BYTES];
        for _ in 0..count {
            file.write_all(&block).map_err(|error| {
                diagnostics::io(
                    "storage.reserve.write",
                    "create_reserve",
                    "emergency_reserve",
                    &error,
                    storage_error,
                )
            })?;
        }
        file.sync_all().map_err(|error| {
            diagnostics::io(
                "storage.reserve.file_sync",
                "create_reserve",
                "emergency_reserve",
                &error,
                storage_error,
            )
        })?;
        crate::fs_durability::sync_directory(directory).map_err(|error| {
            diagnostics::io(
                "storage.reserve.directory_sync",
                "create_reserve",
                "store_directory",
                &error,
                storage_error,
            )
        })?;
    }
    remaining(directory)?;
    Ok(())
}

// formal: core — Classify the existing reserve from logical length and allocated physical blocks. | ledger_store_paths::storage_reserve
pub(crate) fn remaining(directory: &Path) -> Result<u64> {
    let file = paths::open_file(&directory.join("emergency.reserve"), false)?;
    let metadata = file.metadata().map_err(|error| {
        diagnostics::io(
            "storage.reserve.metadata",
            "inspect_reserve",
            "emergency_reserve",
            &error,
            storage_error,
        )
    })?;
    match storage_reserve(metadata.len(), metadata.blocks()) {
        Some(remaining) => Ok(remaining),
        None => {
            tracing::error!(
                predicate = "storage.reserve.allocation",
                operation = "inspect_reserve",
                object_role = "emergency_reserve",
                length = metadata.len(),
                blocks = metadata.blocks(),
                required_bytes = BYTES,
                "runtime ledger reserve allocation refused"
            );
            Err(invalid())
        }
    }
}

// formal: core — Require the classified reserve to be full. | ledger_store_paths::storage_reserve_is_full
pub(crate) fn require(directory: &Path) -> Result<()> {
    if !storage_reserve_is_full(remaining(directory)?) {
        return Err(diagnostics::predicate(
            "storage.reserve.exhausted",
            "require_reserve",
            "emergency_reserve",
            storage_error,
        ));
    }
    Ok(())
}

// formal: no decision — Open, truncate and sync the existing reserve in order.
pub(super) fn release(directory: &Path) -> Result<()> {
    let file = paths::open_file(&directory.join("emergency.reserve"), false)?;
    file.set_len(0).map_err(|error| {
        diagnostics::io(
            "storage.reserve.truncate",
            "release_reserve",
            "emergency_reserve",
            &error,
            storage_error,
        )
    })?;
    file.sync_all().map_err(|error| {
        diagnostics::io(
            "storage.reserve.file_sync",
            "release_reserve",
            "emergency_reserve",
            &error,
            storage_error,
        )
    })
}

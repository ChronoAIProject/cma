//! Read-only source checks and exact, bounded export records.

use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::path::Path;

use serde::{de::DeserializeOwned, Serialize};

use crate::failure::{Result, RuntimeError};
use crate::paths::path_parts;
use cma_runtime::filesystem_rules::{
    agent_home_lexical_prefix, checkpoint_capture_path_equal, descriptor_effect_succeeded,
    descriptor_file_size_allowed, descriptor_open_flags, descriptor_read_probe,
    snapshot_export_link, snapshot_export_open, snapshot_export_read_only, snapshot_export_record,
    HomeParent, SnapshotExportRecord,
};
use cma_runtime::fs_durability_rules::{
    durability_parent_result, durability_sync_target, SyncTarget,
};

const MAX_RECORD_BYTES: u64 = 256 * 1024;

// formal: core — Distinguish absence, require a held regular file and apply the bound before and after reading. | filesystem_rules::snapshot_export_open
pub(super) fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(descriptor_open_flags(
            0,
            libc::O_NOFOLLOW,
            libc::O_CLOEXEC,
            libc::O_NONBLOCK,
        ));
    }
    let observation = options
        .open(path)
        .map_err(|error| (crate::agent_home::home_io_kind(&error), error));
    let Some(file) = snapshot_export_open(observation).map_err(failure)? else {
        return Ok(None);
    };
    let metadata = file.metadata().map_err(failure)?;
    if !durability_sync_target(SyncTarget::File, metadata.is_file(), metadata.is_dir())
        || !descriptor_file_size_allowed(metadata.len(), MAX_RECORD_BYTES)
    {
        return Err(invalid("export record is not a bounded regular file"));
    }
    let mut bytes = Vec::new();
    file.take(descriptor_read_probe(MAX_RECORD_BYTES))
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    if !descriptor_file_size_allowed(bytes.len() as u64, MAX_RECORD_BYTES) {
        return Err(invalid("export record exceeds its size bound"));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| invalid("export record is malformed"))
}

/// Read a Kubernetes projected file (for example a DownwardAPI annotation).
/// Atomic projected volumes expose the file through an in-volume `..data`
/// symlink. Resolve that provider-created link, require the result to remain
/// under the projected mount, then pass the canonical path through the normal
/// no-follow reader so user-controlled links are still rejected.
// formal: core — Require the canonical native components to remain in the projected mount. | filesystem_rules::agent_home_lexical_prefix
pub(super) fn read_projected<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("projected record has no parent"))?;
    let parent = std::fs::canonicalize(parent).map_err(failure)?;
    let canonical = std::fs::canonicalize(path).map_err(failure)?;
    if !agent_home_lexical_prefix(&path_parts(&canonical), &path_parts(&parent)) {
        return Err(invalid("projected record resolves outside its mount"));
    }
    read(&canonical)
}

// formal: core — Use typed replay equality, inspect only native collisions, and return publication failure before cleanup failure. | filesystem_rules::snapshot_export_link
pub(super) fn publish<T: Serialize + DeserializeOwned + PartialEq>(
    path: &Path,
    value: &T,
) -> Result<()> {
    match snapshot_export_record(read::<T>(path)?.as_ref(), value, <T as PartialEq>::eq) {
        SnapshotExportRecord::Replay => return Ok(()),
        SnapshotExportRecord::Refuse => {
            return Err(invalid("export record already names different authority"));
        }
        SnapshotExportRecord::Publish => {}
    }
    let bytes =
        serde_json::to_vec(value).map_err(|_| invalid("export record cannot be encoded"))?;
    if !descriptor_file_size_allowed(bytes.len() as u64, MAX_RECORD_BYTES) {
        return Err(invalid("export record exceeds its size bound"));
    }
    let temporary = path.with_file_name(format!(".export-{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(failure)?;
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(failure)?;
        drop(file);
        let linked = crate::fs_durability::hard_link(&temporary, path)
            .map_err(|error| (crate::agent_home::home_io_kind(&error), error));
        if let Some(collision) = snapshot_export_link(linked).map_err(failure)? {
            let retained = read::<T>(path)?;
            if snapshot_export_record(retained.as_ref(), value, <T as PartialEq>::eq)
                != SnapshotExportRecord::Replay
            {
                return Err(failure(collision));
            }
        }
        Ok(())
    })();
    let cleanup = crate::fs_durability::remove_file(&temporary).map_err(failure);
    durability_parent_result(result, cleanup)
}

// formal: core — Require an absolute native directory with exact canonical components. | filesystem_rules::checkpoint_capture_path_equal
pub(super) fn directory(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || !matches!(
            crate::agent_home::observe_home_parent(path),
            HomeParent::Directory
        )
        || !checkpoint_capture_path_equal(
            &path_parts(&std::fs::canonicalize(path).map_err(failure)?),
            &path_parts(path),
        )
    {
        return Err(invalid(
            "export directories must be canonical real directories",
        ));
    }
    Ok(())
}

// formal: core — Use successful native mount evidence and its read-only bit. | filesystem_rules::snapshot_export_read_only
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // libc uses different flag widths on different Unix targets.
pub(super) fn read_only(path: &Path) -> Result<bool> {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(descriptor_open_flags(
            libc::O_DIRECTORY,
            libc::O_NOFOLLOW,
            libc::O_CLOEXEC,
            0,
        ))
        .open(path)
        .map_err(failure)?;
    let mut status = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // fstatvfs initializes the complete output on success, and the descriptor
    // remains owned by directory until after both the syscall and inspection.
    let result = unsafe { libc::fstatvfs(directory.as_raw_fd(), status.as_mut_ptr()) };
    if !descriptor_effect_succeeded(i64::from(result)) {
        return Err(failure(std::io::Error::last_os_error()));
    }
    let status = unsafe { status.assume_init() };
    // POSIX fstatvfs(), <sys/statvfs.h>, f_flag and ST_RDONLY.
    Ok(snapshot_export_read_only(
        status.f_flag as u64,
        libc::ST_RDONLY as u64,
    ))
}

// formal: no decision — Preserve the fixed refusal on platforms without the Unix observation.
#[cfg(not(unix))]
pub(super) fn read_only(_path: &Path) -> Result<bool> {
    Err(invalid(
        "read-only snapshot mounts are unavailable on this platform",
    ))
}

// formal: no decision — Preserve the export refusal code and the supplied detail.
pub(super) fn invalid(detail: &'static str) -> RuntimeError {
    RuntimeError::rejected("snapshot_export_invalid", detail)
}

// formal: no decision — Report only the native error kind under the fixed export I/O code.
fn failure(error: std::io::Error) -> RuntimeError {
    // Source paths can contain user-controlled file names; keep command logs bounded.
    // The error kind is sufficient to diagnose provider mount failures without
    // exposing paths or file contents from the captured home.
    RuntimeError::unavailable(
        "snapshot_export_io",
        format!(
            "snapshot export storage operation failed ({:?})",
            error.kind()
        ),
    )
}

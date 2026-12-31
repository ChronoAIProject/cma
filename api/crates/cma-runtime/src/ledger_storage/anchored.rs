//! Detached import storage rooted in an owned directory descriptor. No pathname
//! lookup can redirect database, rollback-journal or reserve writes elsewhere.
mod io;
pub(crate) mod probe;
mod vfs;
use super::{connection, invalid, reserve, storage_error};
use crate::failure::Result;
use cma_runtime::held_storage_rules::{
    allocated_reserve, held_file_allowed, reserve_release_plan, ReserveStep,
};
use rusqlite::{Connection, OpenFlags};
use std::ffi::CStr;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
pub(super) use vfs::Vfs;

// formal: core — Check held descriptor ownership, type, links and permissions after openat. | held_storage_rules::held_file_allowed
pub(super) fn file(directory: &File, name: &CStr, flags: i32) -> std::io::Result<File> {
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0o600,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    let meta = file.metadata()?;
    if !held_file_allowed(meta.mode(), meta.nlink(), meta.uid(), unsafe {
        libc::geteuid()
    }) {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
    }
    Ok(file)
}

pub(super) fn open(directory: Arc<File>, pages: u32) -> Result<(Connection, File, Vfs)> {
    let meta = directory.metadata().map_err(|_| storage_error())?;
    if !meta.is_dir()
        || meta.mode() & 0o077 != 0
        || meta.uid() != unsafe { libc::geteuid() }
        || pages < 16
        || pages > i32::MAX as u32
    {
        return Err(invalid());
    }
    let create = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL;
    let lock = file(&directory, c"writer.lock", create).map_err(|_| storage_error())?;
    lock.try_lock().map_err(|_| storage_error())?;
    let database = file(&directory, c"ledger.sqlite3", create).map_err(|_| storage_error())?;
    database.sync_all().map_err(|_| storage_error())?;
    drop(database);
    let mut reserved =
        file(&directory, c"emergency.reserve", create).map_err(|_| storage_error())?;
    let block = [0xa5; 64 * 1024];
    for _ in 0..reserve::BYTES / block.len() as u64 {
        reserved.write_all(&block).map_err(|_| storage_error())?;
    }
    reserved.sync_all().map_err(|_| storage_error())?;
    directory.sync_all().map_err(|_| storage_error())?;
    let vfs = Vfs::new(directory)?;
    let connection = Connection::open_with_flags_and_vfs(
        "ledger.sqlite3",
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        vfs.name(),
    )
    .map_err(|_| storage_error())?;
    connection::configure(&connection, pages)?;
    Ok((connection, lock, vfs))
}

// formal: core — Check the observed allocation of the private reserve. | held_storage_rules::allocated_reserve
pub(crate) fn require(directory: &File) -> Result<()> {
    let reserved =
        file(directory, c"emergency.reserve", libc::O_RDONLY).map_err(|_| storage_error())?;
    let meta = reserved.metadata().map_err(|_| storage_error())?;
    if !allocated_reserve(meta.len(), meta.blocks(), reserve::BYTES) {
        return Err(storage_error());
    }
    Ok(())
}

// formal: core — Apply the reserve plan on the original writable descriptor. | held_storage_rules::reserve_release_plan
pub(super) fn release(directory: &File) -> Result<()> {
    let (name, steps) = reserve_release_plan();
    let name = CStr::from_bytes_with_nul(name).map_err(|_| storage_error())?;
    let file = file(directory, name, libc::O_RDWR).map_err(|_| storage_error())?;
    for step in steps {
        match step {
            ReserveStep::Truncate(length) => file.set_len(length),
            ReserveStep::Sync => file.sync_all(),
        }
        .map_err(|_| storage_error())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;

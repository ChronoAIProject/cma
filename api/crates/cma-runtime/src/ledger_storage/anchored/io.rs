//! Unix descriptor I/O for the restricted held-import VFS. Database byte locks
//! use SQLite's standard POSIX ranges; the outer writer.lock excludes other
//! import connections. WAL and shared-memory methods are deliberately absent.
use cma_runtime::held_storage_rules::{
    file_offset, held_file_control, held_read_step, lock_plan, observed_reserved_lock,
    range_result, reserved_in_memory, retained_lock_level, same_held_file, signed_file_size,
    sqlite_status_precedence, sync_directory_after_file, transfer_window, unlock_plan, ByteRange,
    FileControl, LockPlan, RangeMode, RangeResult, ReadStep, UnlockPlan, PENDING_BYTE,
};
use rusqlite::ffi;
use std::ffi::{c_int, c_void, CStr};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::sync::Arc;
const RESERVED: i64 = PENDING_BYTE + 1;
#[repr(C)]
pub(super) struct Handle {
    base: ffi::sqlite3_file,
    file: File,
    directory: Arc<File>,
    name: &'static CStr,
    level: c_int,
}
impl Handle {
    // formal: no decision — Build the descriptor handle with the fixed SQLite method table.
    pub(super) fn new(file: File, directory: Arc<File>, name: &'static CStr) -> Self {
        Self {
            base: ffi::sqlite3_file { pMethods: &METHODS },
            file,
            directory,
            name,
            level: ffi::SQLITE_LOCK_NONE,
        }
    }
    // formal: core — Translate the requested lock range and classify its fcntl reply. | held_storage_rules::range_result
    fn range(&self, range: ByteRange) -> c_int {
        let kind = match range.mode {
            RangeMode::Read => libc::F_RDLCK,
            RangeMode::Write => libc::F_WRLCK,
            RangeMode::Unlock => libc::F_UNLCK,
        };
        let mut lock = unsafe { std::mem::zeroed::<libc::flock>() };
        lock.l_type = kind as _;
        lock.l_whence = libc::SEEK_SET as _;
        lock.l_start = range.start;
        lock.l_len = range.length;
        let status = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_SETLK, &lock) };
        let errno = std::io::Error::last_os_error().raw_os_error();
        match range_result(status, errno, libc::EAGAIN, libc::EACCES) {
            RangeResult::Set => ffi::SQLITE_OK,
            RangeResult::Busy => ffi::SQLITE_BUSY,
            RangeResult::Failed => ffi::SQLITE_IOERR_LOCK,
        }
    }
}
static METHODS: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 1,
    xClose: Some(close),
    xRead: Some(read),
    xWrite: Some(write),
    xTruncate: Some(truncate),
    xSync: Some(sync),
    xFileSize: Some(size),
    xLock: Some(lock),
    xUnlock: Some(unlock),
    xCheckReservedLock: Some(reserved),
    xFileControl: Some(control),
    xSectorSize: Some(sector),
    xDeviceCharacteristics: Some(characteristics),
    xShmMap: None,
    xShmLock: None,
    xShmBarrier: None,
    xShmUnmap: None,
    xFetch: None,
    xUnfetch: None,
};
// formal: no decision — Drop the SQLite handle and return success.
unsafe extern "C" fn close(file: *mut ffi::sqlite3_file) -> c_int {
    unsafe {
        std::ptr::drop_in_place(file.cast::<Handle>());
    }
    ffi::SQLITE_OK
}
// formal: core — Validate the requested slice and classify the observed read result. | held_storage_rules::held_read_step
unsafe extern "C" fn read(
    file: *mut ffi::sqlite3_file,
    data: *mut c_void,
    len: c_int,
    offset: i64,
) -> c_int {
    let Some((length, offset)) = transfer_window(len, offset) else {
        return ffi::SQLITE_IOERR_READ;
    };
    let f = unsafe { &*file.cast::<Handle>() };
    let bytes = unsafe { std::slice::from_raw_parts_mut(data.cast::<u8>(), length) };
    let mut done = 0;
    while done < bytes.len() {
        let result = f.file.read_at(&mut bytes[done..], offset + done as u64);
        let observed = result.map_err(|error| error.raw_os_error());
        match held_read_step(observed, libc::EINTR) {
            ReadStep::ZeroFill => {
                bytes[done..].fill(0);
                return ffi::SQLITE_IOERR_SHORT_READ;
            }
            ReadStep::Advance(count) => done += count,
            ReadStep::Retry => {}
            ReadStep::Refuse => return ffi::SQLITE_IOERR_READ,
        }
    }
    ffi::SQLITE_OK
}
// formal: core — Validate the requested slice coordinates before writing to the held descriptor. | held_storage_rules::transfer_window
unsafe extern "C" fn write(
    file: *mut ffi::sqlite3_file,
    data: *const c_void,
    len: c_int,
    offset: i64,
) -> c_int {
    let Some((length, offset)) = transfer_window(len, offset) else {
        return ffi::SQLITE_IOERR_WRITE;
    };
    let f = unsafe { &*file.cast::<Handle>() };
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) };
    if f.file.write_all_at(bytes, offset).is_ok() {
        ffi::SQLITE_OK
    } else {
        ffi::SQLITE_IOERR_WRITE
    }
}
// formal: core — Set the length of the held descriptor after checking the signed size. | held_storage_rules::file_offset
unsafe extern "C" fn truncate(file: *mut ffi::sqlite3_file, length: i64) -> c_int {
    let Some(length) = file_offset(length) else {
        return ffi::SQLITE_IOERR_TRUNCATE;
    };
    if unsafe { &*file.cast::<Handle>() }
        .file
        .set_len(length)
        .is_ok()
    {
        ffi::SQLITE_OK
    } else {
        ffi::SQLITE_IOERR_TRUNCATE
    }
}
// formal: core — Sync the directory only after a successful journal sync. | held_storage_rules::sync_directory_after_file
unsafe extern "C" fn sync(file: *mut ffi::sqlite3_file, _: c_int) -> c_int {
    let f = unsafe { &*file.cast::<Handle>() };
    if f.file.sync_all().is_err() {
        return ffi::SQLITE_IOERR_FSYNC;
    }
    if sync_directory_after_file(f.name.to_bytes()) && f.directory.sync_all().is_err() {
        return ffi::SQLITE_IOERR_DIR_FSYNC;
    }
    ffi::SQLITE_OK
}
// formal: core — Convert the observed metadata length or propagate the metadata failure. | held_storage_rules::signed_file_size
unsafe extern "C" fn size(file: *mut ffi::sqlite3_file, length: *mut i64) -> c_int {
    let handle = unsafe { &*file.cast::<Handle>() };
    let observed = handle.file.metadata().ok().map(|metadata| metadata.len());
    let Some(size) = signed_file_size(observed) else {
        return ffi::SQLITE_IOERR_FSTAT;
    };
    unsafe {
        *length = size;
    }
    ffi::SQLITE_OK
}
// formal: core — Apply the requested POSIX locking sequence in order. | held_storage_rules::lock_plan
unsafe extern "C" fn lock(file: *mut ffi::sqlite3_file, requested: c_int) -> c_int {
    let f = unsafe { &mut *file.cast::<Handle>() };
    let result = match lock_plan(f.level, requested) {
        LockPlan::Keep => return ffi::SQLITE_OK,
        LockPlan::Shared(pending, shared, clear) => {
            let status = f.range(pending);
            if status != ffi::SQLITE_OK {
                return status;
            }
            let result = f.range(shared);
            let release = f.range(clear);
            sqlite_status_precedence(result, release)
        }
        LockPlan::Reserved(range) => f.range(range),
        LockPlan::Exclusive(pending, shared) => {
            let status = f.range(pending);
            if status != ffi::SQLITE_OK {
                return status;
            }
            f.level = ffi::SQLITE_LOCK_PENDING;
            f.range(shared)
        }
        LockPlan::Refuse => ffi::SQLITE_IOERR_LOCK,
    };
    f.level = retained_lock_level(result, f.level, requested);
    result
}
// formal: core — Apply the requested downgrade or full unlock to the held file. | held_storage_rules::unlock_plan
unsafe extern "C" fn unlock(file: *mut ffi::sqlite3_file, level: c_int) -> c_int {
    let f = unsafe { &mut *file.cast::<Handle>() };
    let result = match unlock_plan(level) {
        UnlockPlan::All(range) => f.range(range),
        UnlockPlan::Downgrade(shared, clear) => {
            let status = f.range(shared);
            if status != ffi::SQLITE_OK {
                return status;
            }
            f.range(clear)
        }
        UnlockPlan::Refuse => ffi::SQLITE_IOERR_UNLOCK,
    };
    f.level = retained_lock_level(result, f.level, level);
    result
}
// formal: core — Check the owned lock level before querying the kernel. | held_storage_rules::reserved_in_memory
unsafe extern "C" fn reserved(file: *mut ffi::sqlite3_file, result: *mut c_int) -> c_int {
    let f = unsafe { &*file.cast::<Handle>() };
    if reserved_in_memory(f.level) {
        unsafe {
            *result = 1;
        }
        return ffi::SQLITE_OK;
    }
    let mut lock = unsafe { std::mem::zeroed::<libc::flock>() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    lock.l_start = RESERVED;
    lock.l_len = 1;
    let status = unsafe { libc::fcntl(f.file.as_raw_fd(), libc::F_GETLK, &mut lock) };
    let Some(held) = observed_reserved_lock(status, lock.l_type, libc::F_UNLCK as libc::c_short)
    else {
        return ffi::SQLITE_IOERR_CHECKRESERVEDLOCK;
    };
    unsafe {
        *result = held;
    }
    ffi::SQLITE_OK
}
// formal: core — Compare the held file with the directory entry for the SQLite moved query. | held_storage_rules::same_held_file
unsafe extern "C" fn control(file: *mut ffi::sqlite3_file, op: c_int, value: *mut c_void) -> c_int {
    let f = unsafe { &*file.cast::<Handle>() };
    match held_file_control(op) {
        FileControl::LockState => {
            unsafe {
                *value.cast::<c_int>() = f.level;
            }
            ffi::SQLITE_OK
        }
        FileControl::HasMoved => {
            let mut meta = std::mem::MaybeUninit::<libc::stat>::uninit();
            let found = unsafe {
                libc::fstatat(
                    f.directory.as_raw_fd(),
                    f.name.as_ptr(),
                    meta.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } == 0;
            let same = if found {
                let meta = unsafe { meta.assume_init() };
                #[cfg(target_os = "macos")]
                let device = meta.st_dev as u64;
                #[cfg(target_os = "linux")]
                let device = meta.st_dev;
                f.file.metadata().is_ok_and(|original| {
                    same_held_file((original.dev(), original.ino()), (device, meta.st_ino))
                })
            } else {
                false
            };
            unsafe {
                *value.cast::<c_int>() = i32::from(!same);
            }
            ffi::SQLITE_OK
        }
        FileControl::Unsupported => ffi::SQLITE_NOTFOUND,
    }
}
// formal: no decision — Return the fixed sector size.
unsafe extern "C" fn sector(_: *mut ffi::sqlite3_file) -> c_int {
    4096
}
// formal: no decision — Return the fixed absence of device capabilities.
unsafe extern "C" fn characteristics(_: *mut ffi::sqlite3_file) -> c_int {
    0
}

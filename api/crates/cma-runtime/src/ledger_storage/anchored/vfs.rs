//! Restricted SQLite VFS for a newly created, detached held import only.
//! SQL, pager and rollback transactions remain SQLite's; all filesystem names
//! are fixed components resolved relative to the retained directory descriptor.
use super::super::storage_error;
use crate::failure::Result;
use cma_runtime::held_import_rules::{
    journal_unlink_result, ledger_access_observation, ledger_access_shape, ledger_component,
    ledger_delete, ledger_full_path, ledger_name, ledger_open_mode, ledger_owned_entry,
    registry_lookup_allowed, sqlite_succeeded, AccessObservation, JournalUnlink, LedgerComponent,
    RegistryLookup,
};
use rusqlite::ffi;
use std::ffi::{c_char, c_int, CStr, CString};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::sync::{Arc, Mutex};

// SQLite serializes individual registry calls. Keep the lookup and insertion
// together so two registrations cannot publish the same retained directory.
static REGISTRY: Mutex<()> = Mutex::new(());

#[repr(C)]
struct Registration {
    raw: ffi::sqlite3_vfs,
    directory: Arc<File>,
}
pub(in crate::ledger_storage) struct Vfs {
    registration: Box<Registration>,
    name: CString,
}
impl Vfs {
    // formal: core — SQLite registry observations go through sqlite_succeeded and registry_lookup_allowed under the registry mutex. | held_import_rules::registry_lookup_allowed
    pub(super) fn new(directory: Arc<File>) -> Result<Self> {
        let metadata = directory.metadata().map_err(|_| storage_error())?;
        let name = CString::new(format!(
            "held-import-{:x}-{:x}",
            metadata.dev(),
            metadata.ino()
        ))
        .map_err(|_| storage_error())?;
        let _registry = REGISTRY.lock().map_err(|_| storage_error())?;
        unsafe {
            if !sqlite_succeeded(ffi::sqlite3_initialize()) {
                return Err(storage_error());
            }
            let parent = ffi::sqlite3_vfs_find(std::ptr::null());
            if !registry_lookup_allowed(RegistryLookup::Default, !parent.is_null()) {
                return Err(storage_error());
            }
            let incumbent = ffi::sqlite3_vfs_find(name.as_ptr());
            if !registry_lookup_allowed(RegistryLookup::Candidate, !incumbent.is_null()) {
                return Err(storage_error());
            }
            let mut raw = *parent;
            raw.zName = name.as_ptr();
            raw.szOsFile = std::mem::size_of::<super::io::Handle>() as c_int;
            raw.xOpen = Some(open);
            raw.xDelete = Some(delete);
            raw.xAccess = Some(access);
            raw.xFullPathname = Some(full_path);
            let mut registration = Box::new(Registration { raw, directory });
            if !sqlite_succeeded(ffi::sqlite3_vfs_register(&mut registration.raw, 0)) {
                return Err(storage_error());
            }
            Ok(Self { registration, name })
        }
    }
    // formal: no decision — Borrow the generated ASCII VFS name.
    pub(super) fn name(&self) -> &str {
        self.name.to_str().expect("generated ASCII VFS name")
    }
}
impl Drop for Vfs {
    // formal: core — Unregister under the SQLite registry mutex and log a failing sqlite_succeeded observation. | held_import_rules::sqlite_succeeded
    fn drop(&mut self) {
        // The worker closes its connection and every handle before unregistering.
        let _registry = match REGISTRY.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::error!(
                    phase = "held_import_vfs_registry",
                    "ledger registry poisoned"
                );
                poisoned.into_inner()
            }
        };
        if !sqlite_succeeded(unsafe { ffi::sqlite3_vfs_unregister(&mut self.registration.raw) }) {
            tracing::error!(
                phase = "unregister_held_import_vfs",
                "ledger cleanup failed"
            );
        }
    }
}
// formal: core — SQLite supplies a nullable CStr to ledger_component. | held_import_rules::ledger_component
unsafe fn component(name: *const c_char) -> Option<LedgerComponent> {
    let path = if name.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(name) }.to_bytes())
    };
    ledger_component(path)
}

// formal: core — Copy exactly the terminated bytes selected by ledger_full_path into SQLite's buffer. | held_import_rules::ledger_full_path
unsafe extern "C" fn full_path(
    _: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    len: c_int,
    out: *mut c_char,
) -> c_int {
    let input = if name.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(name) }.to_bytes())
    };
    let Some(path) = ledger_full_path(input, len) else {
        return ffi::SQLITE_CANTOPEN;
    };
    unsafe {
        std::ptr::copy_nonoverlapping(path.as_ptr().cast(), out, path.len());
    }
    ffi::SQLITE_OK
}
// formal: core — Open the component named by ledger_name under the retained descriptor with the flags from ledger_open_mode. | held_import_rules::ledger_open_mode
unsafe extern "C" fn open(
    vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    output: *mut ffi::sqlite3_file,
    flags: c_int,
    actual: *mut c_int,
) -> c_int {
    let Some(component) = (unsafe { component(name) }) else {
        return ffi::SQLITE_CANTOPEN;
    };
    let Some(mode) = ledger_open_mode(
        component,
        flags,
        (libc::O_RDONLY, libc::O_RDWR),
        libc::O_CREAT,
        libc::O_EXCL,
    ) else {
        return ffi::SQLITE_CANTOPEN;
    };
    let name =
        CStr::from_bytes_with_nul(ledger_name(component)).expect("canonical ledger component");
    let directory = unsafe { &(*vfs.cast::<Registration>()).directory };
    let file = match super::file(directory, name, mode) {
        Ok(file) => file,
        Err(_) => return ffi::SQLITE_CANTOPEN,
    };
    unsafe {
        output
            .cast::<super::io::Handle>()
            .write(super::io::Handle::new(file, Arc::clone(directory), name));
        if !actual.is_null() {
            *actual = flags;
        }
    }
    ffi::SQLITE_OK
}
// formal: core — Classify fstatat and captured errno before checking the observed entry metadata. | held_import_rules::ledger_access_observation
#[allow(clippy::useless_conversion)] // libc stat member widths differ on macOS and Linux.
unsafe extern "C" fn access(
    vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    _: c_int,
    exists: *mut c_int,
) -> c_int {
    let Some(component) = (unsafe { component(name) }) else {
        return ffi::SQLITE_IOERR_ACCESS;
    };
    let name =
        CStr::from_bytes_with_nul(ledger_name(component)).expect("canonical ledger component");
    let directory = unsafe { &(*vfs.cast::<Registration>()).directory };
    let mut meta = std::mem::MaybeUninit::<libc::stat>::uninit();
    let status = unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            name.as_ptr(),
            meta.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    // Unix std maps ENOENT to NotFound. Capture errno before any other call.
    let errno = if status != 0 {
        std::io::Error::last_os_error().raw_os_error()
    } else {
        None
    };
    let present = match ledger_access_observation(status, errno, libc::ENOENT) {
        AccessObservation::Missing => 0,
        AccessObservation::Refuse => return ffi::SQLITE_IOERR_ACCESS,
        AccessObservation::Entry => {
            let meta = unsafe { meta.assume_init() };
            if !ledger_access_shape(meta.st_mode.into(), meta.st_nlink.into()) {
                return ffi::SQLITE_IOERR_ACCESS;
            }
            let Some(nonempty) =
                ledger_owned_entry(meta.st_uid, unsafe { libc::geteuid() }, meta.st_size)
            else {
                return ffi::SQLITE_IOERR_ACCESS;
            };
            nonempty
        }
    };
    unsafe {
        *exists = present;
    }
    ffi::SQLITE_OK
}
// formal: core — Apply the ledger_delete plan through unlinkat and sync the retained directory when requested. | held_import_rules::ledger_delete
unsafe extern "C" fn delete(vfs: *mut ffi::sqlite3_vfs, name: *const c_char, sync: c_int) -> c_int {
    let Some((target, sync_directory)) = ledger_delete(unsafe { component(name) }, sync) else {
        return ffi::SQLITE_IOERR_DELETE;
    };
    let directory = unsafe { &(*vfs.cast::<Registration>()).directory };
    let name = CStr::from_bytes_with_nul(ledger_name(target)).expect("canonical ledger component");
    let status = unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) };
    match journal_unlink_result(status, sync_directory) {
        JournalUnlink::Refuse => ffi::SQLITE_IOERR_DELETE,
        JournalUnlink::Done => ffi::SQLITE_OK,
        JournalUnlink::SyncDirectory => directory
            .sync_all()
            .map_or(ffi::SQLITE_IOERR_DIR_FSYNC, |()| ffi::SQLITE_OK),
    }
}

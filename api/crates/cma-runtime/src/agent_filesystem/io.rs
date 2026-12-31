//! Descriptor-relative helpers. Every name stays beneath an owned directory FD.
use super::{io_error, rejected};
use crate::failure::{Result, RuntimeError};
use cma_runtime::filesystem_rules::{
    descriptor_component_allowed, descriptor_descent, descriptor_directory_read_error,
    descriptor_effect_succeeded, descriptor_entry_visible, descriptor_file_size_allowed,
    descriptor_listing_count_allowed, descriptor_mkdir_existing, descriptor_open_flags,
    descriptor_open_result, descriptor_read_probe, descriptor_rename_collision,
    descriptor_rename_source, descriptor_unlink_flags,
};
use cma_runtime_wire::agent_filesystem::MAX_AGENT_FILE_ENTRIES;
use std::{
    ffi::{CStr, CString},
    fs::File,
    io::Read as _,
    os::{
        fd::{AsRawFd as _, FromRawFd as _},
        unix::fs::MetadataExt as _,
    },
};

// formal: core — Traverse the validated wire path using the checked root and directory creation intent. | filesystem_rules::descriptor_descent
pub(super) fn descend(root: &File, path: &str, create: bool) -> Result<File> {
    if !cma_runtime_wire::agent_filesystem::valid_path(path) {
        return Err(rejected("filesystem path is invalid"));
    }
    let mut current = root.try_clone().map_err(io_error)?;
    let Some(create) = descriptor_descent(path.as_bytes(), create) else {
        return Ok(current);
    };
    for component in path.split('/') {
        if create {
            mkdir(&current, component)?;
        }
        current = open_at(&current, component, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
    }
    Ok(current)
}
// formal: core — Refuse the root and descend with the original creation intent on a validated wire path. | filesystem_rules::descriptor_descent
pub(super) fn parent(root: &File, path: &str, create: bool) -> Result<(File, String)> {
    let create = descriptor_descent(path.as_bytes(), create)
        .filter(|_| cma_runtime_wire::agent_filesystem::valid_path(path))
        .ok_or_else(|| rejected("file path must remain below /home"))?;
    let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
    Ok((descend(root, directory, create)?, name.into()))
}
// formal: core — Apply all three descriptor protections before transferring the observed successful descriptor. | filesystem_rules::descriptor_open_flags
pub(crate) fn open_at(parent: &File, name: &str, flags: i32, mode: libc::mode_t) -> Result<File> {
    let name = cstring(name)?;
    // SAFETY: name is one validated component, and parent is a retained directory descriptor.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            descriptor_open_flags(flags, libc::O_NOFOLLOW, libc::O_CLOEXEC, libc::O_NONBLOCK),
            libc::c_uint::from(mode),
        )
    };
    match descriptor_open_result(fd) {
        None => Err(io_error(std::io::Error::last_os_error())),
        // SAFETY: openat returned a fresh owned descriptor, transferred once.
        Some(fd) => Ok(unsafe { File::from_raw_fd(fd) }),
    }
}
// formal: core — Observe the original no-follow stat before consuming its initialized buffer. | filesystem_rules::descriptor_effect_succeeded
pub(crate) fn stat(parent: &File, name: &str) -> Result<libc::stat> {
    let name = cstring(name)?;
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: metadata points to adequate writable storage; path/FD remain live.
    let status = unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if !descriptor_effect_succeeded(status.into()) {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    // SAFETY: successful fstatat initialized the entire stat structure.
    Ok(unsafe { metadata.assume_init() })
}
// formal: core — Read the directory stream through the checked end-or-error rule. | filesystem_rules::descriptor_directory_read_error
pub(crate) fn names(directory: &File) -> Result<Vec<String>> {
    // SAFETY: readdir returns a valid entry until the next read, or null with errno.
    unsafe { names_with(directory, |stream, _| libc::readdir(stream)) }
}

/// Collect the directory entries produced by the supplied reader.
///
/// # Safety
/// The reader must follow readdir's stream, entry lifetime and errno contract.
// formal: core — Return the collected children only after the checked end of directory. | filesystem_rules::descriptor_directory_read_error
pub(super) unsafe fn names_with(
    directory: &File,
    mut read_entry: impl FnMut(*mut libc::DIR, *mut libc::c_int) -> *mut libc::dirent,
) -> Result<Vec<String>> {
    use std::os::fd::IntoRawFd as _;
    let fd = directory.try_clone().map_err(io_error)?.into_raw_fd();
    // SAFETY: fdopendir takes ownership of this fresh directory FD on success.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        // SAFETY: failure retains ownership of fd; transfer it back into File.
        drop(unsafe { File::from_raw_fd(fd) });
        return Err(io_error(std::io::Error::last_os_error()));
    }
    struct Directory(*mut libc::DIR);
    impl Drop for Directory {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let stream = Directory(stream);
    // SAFETY: each platform accessor returns the calling thread's live errno.
    #[cfg(target_os = "linux")]
    let errno = unsafe { libc::__errno_location() };
    #[cfg(target_os = "macos")]
    let errno = unsafe { libc::__error() };

    let mut out = Vec::new();
    loop {
        // POSIX readdir() returns null for both EOF and errors (pubs.opengroup.org/onlinepubs/9799919799/functions/readdir.html).
        unsafe { errno.write(0) };
        let entry = read_entry(stream.0, errno);
        if entry.is_null() {
            let observed = unsafe { errno.read() };
            if let Some(code) = descriptor_directory_read_error(observed) {
                return Err(io_error(std::io::Error::from_raw_os_error(code)));
            }
            break;
        }
        // SAFETY: d_name is a NUL-terminated name valid until the next readdir.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }
            .to_str()
            .map_err(|_| rejected("file name is not valid UTF-8"))?;
        if !descriptor_entry_visible(name.as_bytes()) {
            continue;
        }
        cstring(name)?;
        out.push(name.into());
        if !descriptor_listing_count_allowed(out.len(), MAX_AGENT_FILE_ENTRIES) {
            return Err(rejected("directory contains too many entries"));
        }
    }
    Ok(out)
}
// formal: core — Open the descriptor-relative child and pass the actual descriptor and read limit to the checked byte gate. | filesystem_rules::descriptor_file_size_allowed
pub(crate) fn read_regular(parent: &File, name: &str, limit: u64) -> Result<Vec<u8>> {
    let file = open_at(parent, name, libc::O_RDONLY, 0)?;
    read_held_regular(&file, limit)
}

#[allow(clippy::useless_conversion)] // libc file kind widths depend on the platform.
// formal: core — Bound the observed regular file and the resulting bytes with the same caller limit. | filesystem_rules::descriptor_file_size_allowed
pub(super) fn read_held_regular(file: &File, limit: u64) -> Result<Vec<u8>> {
    let metadata = file.metadata().map_err(io_error)?;
    if !descriptor_rename_source(
        metadata.mode(),
        metadata.nlink(),
        libc::S_IFMT.into(),
        libc::S_IFREG.into(),
    ) {
        return Err(rejected("path is not an single-link regular file"));
    }
    if !descriptor_file_size_allowed(metadata.len(), limit) {
        return Err(RuntimeError::rejected(
            "file_too_large",
            "file exceeds the requested read limit",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    // All callers use MAX_AGENT_FILE_BYTES or the request bound checked against it.
    file.take(descriptor_read_probe(limit))
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if !descriptor_file_size_allowed(bytes.len() as u64, limit) {
        return Err(RuntimeError::rejected(
            "file_too_large",
            "file grew beyond the read limit",
        ));
    }
    Ok(bytes)
}
// formal: core — Sync a newly created entry and preserve only the native existing-entry outcome. | filesystem_rules::descriptor_mkdir_existing
pub(super) fn mkdir(parent: &File, name: &str) -> Result<()> {
    let name = cstring(name)?;
    // SAFETY: name is a single component beneath the retained directory.
    let status = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
    if descriptor_effect_succeeded(status.into()) {
        parent.sync_all().map_err(io_error)?;
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    // Rust std's Unix decode_error_kind maps EEXIST to AlreadyExists (Rust 1.96.1, library/std/src/sys/io/error/unix.rs).
    if descriptor_mkdir_existing(error.raw_os_error(), libc::EEXIST) {
        Ok(())
    } else {
        Err(io_error(error))
    }
}
// formal: core — Apply the native descriptor-relative rename success rule to its original result. | filesystem_rules::descriptor_effect_succeeded
pub(super) fn rename(parent: &File, from: &str, to: &str) -> Result<()> {
    let from = cstring(from)?;
    let to = cstring(to)?;
    // SAFETY: both names are confined single components under the same retained FD.
    let status = unsafe {
        libc::renameat(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
        )
    };
    if descriptor_effect_succeeded(status.into()) {
        Ok(())
    } else {
        Err(io_error(std::io::Error::last_os_error()))
    }
}

// formal: core — Map the native no-replace outcome and exact conflict errno. | filesystem_rules::descriptor_rename_collision
pub(super) fn rename_noreplace(parent: &File, from: &str, to: &str) -> Result<()> {
    let from = cstring(from)?;
    let to = cstring(to)?;
    // SAFETY: both names are confined single components under the same retained FD.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[allow(clippy::useless_conversion)] // The syscall result width is platform-specific.
    if descriptor_effect_succeeded(result.into()) {
        Ok(())
    } else {
        let error = std::io::Error::last_os_error();
        // POSIX rename() permits EEXIST or ENOTEMPTY for a populated destination directory (pubs.opengroup.org/onlinepubs/9799919799/functions/rename.html).
        if descriptor_rename_collision(error.raw_os_error(), libc::EEXIST, libc::ENOTEMPTY) {
            return Err(RuntimeError::rejected(
                "file_name_taken",
                "destination already exists",
            ));
        }
        Err(io_error(error))
    }
}
// formal: core — Pass the checked native removal flag and map the original syscall result. | filesystem_rules::descriptor_unlink_flags
pub(super) fn unlink(parent: &File, name: &str, directory: bool) -> Result<()> {
    let name = cstring(name)?;
    // SAFETY: unlinkat acts on the named entry without following a symlink.
    let status = unsafe {
        libc::unlinkat(
            parent.as_raw_fd(),
            name.as_ptr(),
            descriptor_unlink_flags(directory, libc::AT_REMOVEDIR),
        )
    };
    if descriptor_effect_succeeded(status.into()) {
        Ok(())
    } else {
        Err(io_error(std::io::Error::last_os_error()))
    }
}
// formal: core — Validate the original component bytes before passing them to the C string codec. | filesystem_rules::descriptor_component_allowed
pub(super) fn cstring(name: &str) -> Result<CString> {
    if !descriptor_component_allowed(name.as_bytes()) {
        return Err(rejected("file component is invalid"));
    }
    CString::new(name).map_err(|_| rejected("file component is invalid"))
}

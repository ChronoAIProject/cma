use super::attributes_policy::archive_byte_order;
use super::directory_observation::{
    archive_native_path_end, archive_path_anchor, archive_root_is_admitted, archive_walk_part,
    archive_xattr_query, ArchiveDirectoryPart, ArchivePathAnchor,
};
use super::directory_policy::{
    archive_directory_child, archive_directory_end, archive_existing_path, ARCHIVE_EXISTS_ERRNO,
};
use super::entry_policy::{archive_entry_kind, archive_symlink_bytes, ArchiveEntryKind};
use super::socket_policy::{socket_call_succeeded, socket_descriptor};
use super::tree_limits::archive_entry_slot_available;
use super::*;
use std::ffi::{CStr, CString};
use std::os::{
    fd::{AsRawFd, FromRawFd},
    unix::{ffi::OsStrExt, fs::OpenOptionsExt},
};
use std::path::Component;

const _: () = assert!(ARCHIVE_EXISTS_ERRNO == libc::EEXIST);
// libc 0.2.190 src/unix/bsd/apple/mod.rs defines the Apple fcntl F_GETPATH command.
const APPLE_GET_PATH: libc::c_int = 50;

pub(super) struct Directory(File);
impl Directory {
    // formal: core — Start at the actual absolute root and apply the checked component choice before each child open. | archive_source::directory_observation::archive_walk_part
    pub(super) fn root(path: &Path) -> Result<Self> {
        let mut components = path.components();
        if !archive_root_is_admitted(components.next().map(observe_component)) {
            return Err(INVALID);
        }
        let mut current = Self(
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open("/")
                .map_err(|_| INVALID)?,
        );
        for component in components {
            if let Some(name) =
                archive_walk_part(observe_component(component)).map_err(|_| INVALID)?
            {
                current = current.child(name)?;
            }
        }
        Ok(current)
    }
    // formal: core — Preserve the checked path, the no-follow read results and the zero-capacity size probe. | archive_source::directory_observation::archive_xattr_query
    pub(super) fn attributes(&self, name: Option<&[u8]>) -> Result<Vec<(String, String)>> {
        let path = anchored_path(&self.0, name)?;
        super::attributes::read(
            &path,
            |path, buffer| {
                let result = match buffer {
                    Some(buffer) if !archive_xattr_query(buffer.len()) => {
                        rustix::fs::llistxattr(path, buffer)
                    }
                    _ => rustix::fs::llistxattr_query(path),
                };
                result.map_or(-1, |size| size as isize)
            },
            |path, key, buffer| {
                let result = match buffer {
                    Some(buffer) if !archive_xattr_query(buffer.len()) => {
                        rustix::fs::lgetxattr(path, key, buffer)
                    }
                    _ => rustix::fs::lgetxattr_query(path, key),
                };
                result.map_or(-1, |size| size as isize)
            },
        )
    }
    // formal: core — Open the exact retained directory through a fresh descriptor. | archive_source::socket_policy::socket_descriptor
    pub(super) fn clone_dir(&self) -> Result<Self> {
        Ok(Self(self.open(b".", libc::O_DIRECTORY)?))
    }
    // formal: core — Use the actual successful no-follow descriptor. | archive_source::socket_policy::socket_descriptor
    fn open(&self, name: &[u8], flags: i32) -> Result<File> {
        let name = CString::new(name).map_err(|_| INVALID)?;
        // The parent descriptor is retained and all opens reject symlinks. A
        // replaced path cannot redirect an admitted read outside that directory.
        let fd = unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK | flags,
            )
        };
        let opened = socket_descriptor(fd).ok_or(INVALID)?;
        Ok(unsafe { File::from_raw_fd(opened) })
    }
    // formal: core — Open the intended child beneath the retained descriptor. | archive_source::socket_policy::socket_descriptor
    pub(super) fn child(&self, name: &[u8]) -> Result<Self> {
        Ok(Self(self.open(name, libc::O_DIRECTORY)?))
    }
    // formal: core — Reject any opened handle whose observed native mode is not a regular file. | archive_source::entry_policy::archive_entry_kind
    pub(super) fn file(&self, name: &[u8]) -> Result<File> {
        let file = self.open(name, 0)?;
        if !matches!(
            archive_entry_kind(file.metadata().map_err(|_| INVALID)?.mode()),
            Some(ArchiveEntryKind::File)
        ) {
            return Err(INVALID);
        }
        Ok(file)
    }
    // formal: no decision — Forward the metadata result from the exact retained descriptor.
    pub(super) fn metadata(&self) -> Result<Metadata> {
        self.0.metadata().map_err(|_| INVALID)
    }
    // formal: core — Use the exact exclusive open result and treat only native EEXIST as a collision. | archive_source::directory_policy::archive_existing_path
    pub(super) fn create_private(&self, name: &[u8]) -> Result<Option<File>> {
        let name = CString::new(name).map_err(|_| INVALID)?;
        let fd = unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if let Some(opened) = socket_descriptor(fd) {
            return Ok(Some(unsafe { File::from_raw_fd(opened) }));
        }
        if archive_existing_path(std::io::Error::last_os_error().raw_os_error()) {
            Ok(None)
        } else {
            Err(INVALID)
        }
    }
    // formal: no decision — Forward sync for the exact retained directory.
    pub(super) fn sync(&self) -> Result<()> {
        self.0.sync_all().map_err(|_| INVALID)
    }
    // formal: core — Pass the exact retained directory and leaf to the checked socket restoration. | archive_source::socket_policy::socket_component_allowed
    pub(super) fn socket(&self, name: &[u8]) -> Result<()> {
        super::socket::restore(&self.0, name)
    }
    // formal: core — Observe readdir and errno, filter reserved names and order the remaining raw names. | archive_source::attributes_policy::archive_byte_order
    pub(super) fn names(&self) -> Result<Vec<Vec<u8>>> {
        // fdopendir owns this independent descriptor, so enumeration never
        // changes the offset or lifetime of the retained source handle.
        use std::os::fd::IntoRawFd;
        let fd = self.open(b".", libc::O_DIRECTORY)?.into_raw_fd();
        let ptr = unsafe { libc::fdopendir(fd) };
        if ptr.is_null() {
            unsafe {
                libc::close(fd);
            }
            return Err(INVALID);
        }
        struct Listing(*mut libc::DIR);
        impl Drop for Listing {
            // formal: no decision — Close the exact directory stream that owns the independent descriptor.
            fn drop(&mut self) {
                unsafe {
                    libc::closedir(self.0);
                }
            }
        }
        let listing = Listing(ptr);
        let mut names = Vec::new();
        loop {
            // errno must distinguish EOF from an enumeration failure.
            errno::set_errno(errno::Errno(0));
            let entry = unsafe { libc::readdir(listing.0) };
            let observed_errno = errno::errno().0;
            if entry.is_null() {
                if !archive_directory_end(Some(observed_errno)) {
                    return Err(INVALID);
                }
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if !archive_directory_child(name) {
                continue;
            }
            if !archive_entry_slot_available(names.len()) {
                return Err(INVALID);
            }
            names.push(name.to_vec());
        }
        names.sort_by(|left, right| archive_byte_order(left, right));
        Ok(names)
    }
    // formal: core — Use the observed no-follow entry type and bounded original link target bytes. | archive_source::entry_policy::archive_entry_kind
    #[allow(clippy::unnecessary_cast)] // mode_t widths differ across Unix targets.
    pub(super) fn entry(&self, name: &[u8]) -> Result<(SourceMetadata, ArchiveEntryKind, Kind)> {
        let name = CString::new(name).map_err(|_| INVALID)?;
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        let status = unsafe {
            libc::fstatat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                st.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if !socket_call_succeeded(status) {
            return Err(INVALID);
        }
        let st = unsafe { st.assume_init() };
        let observed_kind = archive_entry_kind(st.st_mode as u32).ok_or(INVALID)?;
        let kind = match observed_kind {
            ArchiveEntryKind::Directory => Kind::Directory,
            ArchiveEntryKind::File => Kind::File,
            ArchiveEntryKind::Socket => Kind::Socket,
            ArchiveEntryKind::Fifo => Kind::Fifo,
            ArchiveEntryKind::Symlink => {
                let mut bytes = vec![0u8; 65536];
                let size = unsafe {
                    libc::readlinkat(
                        self.0.as_raw_fd(),
                        name.as_ptr(),
                        bytes.as_mut_ptr().cast(),
                        bytes.len(),
                    )
                };
                let length = archive_symlink_bytes(size, bytes.len()).ok_or(INVALID)?;
                bytes.truncate(length);
                Kind::Symlink {
                    target: STANDARD.encode(bytes),
                }
            }
        };
        // POSIX stat values are copied explicitly; no struct transmute or
        // path-based metadata lookup introduces a second filesystem authority.
        let metadata = stat_metadata(&st);
        Ok((metadata, observed_kind, kind))
    }
}
// formal: no decision — Project the native path component tag and its original name bytes.
fn observe_component(component: Component<'_>) -> ArchiveDirectoryPart<'_> {
    match component {
        Component::RootDir => ArchiveDirectoryPart::Root,
        Component::Normal(name) => ArchiveDirectoryPart::Name(name.as_bytes()),
        _ => ArchiveDirectoryPart::Unsupported,
    }
}

// formal: core — Select the supported native path observation and preserve the first terminating byte. | archive_source::directory_observation::archive_path_anchor
fn anchored_path(directory: &File, name: Option<&[u8]>) -> Result<CString> {
    let mut path = match archive_path_anchor(std::env::consts::OS) {
        ArchivePathAnchor::DescriptorLink => {
            format!("/proc/self/fd/{}/", directory.as_raw_fd()).into_bytes()
        }
        ArchivePathAnchor::NativePath => {
            let mut path = vec![0u8; libc::PATH_MAX as usize];
            let status =
                unsafe { libc::fcntl(directory.as_raw_fd(), APPLE_GET_PATH, path.as_mut_ptr()) };
            socket_descriptor(status).ok_or(INVALID)?;
            let length = archive_native_path_end(&path).ok_or(INVALID)?;
            path.truncate(length);
            path.push(b'/');
            path
        }
        ArchivePathAnchor::Unsupported => return Err(INVALID),
    };
    path.extend(name.unwrap_or(b"."));
    CString::new(path).map_err(|_| INVALID)
}

// formal: no decision — Copy native stat fields with the original timestamp and integer representations.
#[allow(clippy::unnecessary_cast)] // POSIX integer widths differ on macOS/Linux.
fn stat_metadata(s: &libc::stat) -> SourceMetadata {
    SourceMetadata {
        device: s.st_dev as u64,
        inode: s.st_ino as u64,
        mode: s.st_mode as u32,
        uid: s.st_uid,
        gid: s.st_gid,
        length: s.st_size as u64,
        links: s.st_nlink as u64,
        modified_seconds: s.st_mtime as i64,
        modified_nanos: s.st_mtime_nsec as i64,
        changed_seconds: s.st_ctime as i64,
        changed_nanos: s.st_ctime_nsec as i64,
    }
}

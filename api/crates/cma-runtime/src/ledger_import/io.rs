//! Descriptor-relative read-only traversal. No ancestor or leaf symlink follows.
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

use cma_runtime::ledger_import_io::{
    ImportComponent, ImportDirectoryStep, ImportNativePart, ImportOpen, ImportOpenFlags,
    import_absolute_path, import_bounded_private_file, import_component, import_directory_ended,
    import_directory_skips, import_directory_step, import_file_identity_matches, import_hash_chunk,
    import_mount_flag, import_open_descriptor, import_open_flags, import_owned_file,
    import_private_file, import_read_probe, import_read_progress, import_read_size_matches,
};

use super::{Budget, changed, invalid, invalid_guard, invalid_io};
use crate::failure::Result;

pub(crate) struct Directory(pub(super) File);

const OPEN_FLAGS: ImportOpenFlags = ImportOpenFlags {
    read_only: libc::O_RDONLY,
    no_follow: libc::O_NOFOLLOW,
    close_on_exec: libc::O_CLOEXEC,
    nonblocking: libc::O_NONBLOCK,
};

pub(crate) use cma_runtime::ledger_import_io::Identity;

impl Directory {
    pub(super) fn sync_file(&self, name: &str) -> Result<()> {
        self.file_identity(name)?;
        self.open_at(name, 0)?
            .ok_or_else(changed)?
            .sync_all()
            .map_err(|_| super::plan_io::storage())
    }

    // formal: core — Inspect the original descriptor only after proving the private regular-file observations. | ledger_import_io::import_private_file
    pub(super) fn file_identity(&self, name: &str) -> Result<Identity> {
        let file = self.open_at(name, 0)?.ok_or_else(changed)?;
        let metadata = file
            .metadata()
            .map_err(|e| invalid_io("io.file_identity.fstat", e))?;
        if !import_private_file(
            metadata.is_file(),
            metadata.nlink(),
            metadata.mode(),
            metadata.uid(),
            unsafe { libc::geteuid() },
        ) {
            return Err(invalid_guard("io.file_identity.private_regular_file"));
        }
        Ok(Identity::from(metadata))
    }

    // formal: core — Require exact progress and retained file identity while streaming the original contents. | ledger_import_io::import_read_progress
    pub(super) fn hash_file(
        &self,
        name: &str,
        maximum: u64,
        budget: &mut Budget,
    ) -> Result<String> {
        use sha2::{Digest, Sha256};
        let mut file = self.open_at(name, 0)?.ok_or_else(changed)?;
        let metadata = file
            .metadata()
            .map_err(|e| invalid_io("io.hash_file.fstat", e))?;
        if !import_bounded_private_file(
            metadata.is_file(),
            metadata.len(),
            maximum,
            metadata.nlink(),
            metadata.mode(),
            metadata.uid(),
            unsafe { libc::geteuid() },
        ) {
            return Err(invalid_guard("io.hash_file.private_bounded_regular_file"));
        }
        let before = Identity::from(metadata);
        budget.file(before.bytes)?;
        let mut remaining = before.bytes;
        let mut buffer = [0; 65536];
        let mut hash = Sha256::new();
        while remaining > 0 {
            budget.check()?;
            let size = usize::try_from(import_hash_chunk(remaining, buffer.len() as u64))
                .map_err(|_| invalid())?;
            let count = file
                .read(&mut buffer[..size])
                .map_err(|e| invalid_io("io.hash_file.read", e))?;
            let next = import_read_progress(remaining, count as u64).ok_or_else(changed)?;
            hash.update(&buffer[..count]);
            remaining = next;
        }
        let current = self.open_at(name, 0)?.ok_or_else(changed)?;
        if !import_file_identity_matches(
            &before,
            &Identity::from(
                file.metadata()
                    .map_err(|e| invalid_io("io.hash_file.retained_fstat", e))?,
            ),
        ) || !import_file_identity_matches(
            &before,
            &Identity::from(
                current
                    .metadata()
                    .map_err(|e| invalid_io("io.hash_file.current_fstat", e))?,
            ),
        ) {
            return Err(changed());
        }
        Ok(crate::command::hex(&hash.finalize()))
    }

    // formal: core — Use the checked read probe and require the original observed identity before returning decoded data. | ledger_import_io::import_read_probe
    pub(super) fn deserialize<T: serde::de::DeserializeOwned>(
        &self,
        name: &str,
        maximum: u64,
        budget: &mut Budget,
    ) -> Result<(T, String)> {
        use sha2::{Digest, Sha256};
        let file = self.open_at(name, 0)?.ok_or_else(changed)?;
        let metadata = file
            .metadata()
            .map_err(|e| invalid_io("io.deserialize.fstat", e))?;
        if !import_owned_file(
            metadata.is_file(),
            metadata.len(),
            maximum,
            metadata.uid(),
            unsafe { libc::geteuid() },
        ) {
            return Err(invalid_guard("io.deserialize.owned_bounded_regular_file"));
        }
        let before = Identity::from(metadata);
        if !before.sealed_file() {
            return Err(invalid_guard("io.deserialize.sealed_file"));
        }
        budget.file(before.bytes)?;
        struct HashReader<R> {
            reader: R,
            hash: Sha256,
        }
        impl<R: Read> Read for HashReader<R> {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                let read = self.reader.read(bytes)?;
                self.hash.update(&bytes[..read]);
                Ok(read)
            }
        }
        let mut reader = HashReader {
            reader: std::io::BufReader::new(
                (&file).take(import_read_probe(maximum).ok_or_else(invalid)?),
            ),
            hash: Sha256::new(),
        };
        // Stream decoding: never retain a second manifest-sized byte buffer.
        let value = serde_json::from_reader(&mut reader).map_err(|_| invalid())?;
        let current = self.open_at(name, 0)?.ok_or_else(changed)?;
        if !import_file_identity_matches(
            &before,
            &Identity::from(
                file.metadata()
                    .map_err(|e| invalid_io("io.deserialize.retained_fstat", e))?,
            ),
        ) || !import_file_identity_matches(
            &before,
            &Identity::from(
                current
                    .metadata()
                    .map_err(|e| invalid_io("io.deserialize.current_fstat", e))?,
            ),
        ) {
            return Err(changed());
        }
        budget.check()?;
        Ok((value, crate::command::hex(&reader.hash.finalize())))
    }

    // formal: core — Open only an absolute path, keeping the root and descending through original normal components. | ledger_import_io::import_directory_step
    pub(crate) fn open(path: &Path) -> Result<Self> {
        if !import_absolute_path(path.as_os_str().as_encoded_bytes()) {
            return Err(invalid_guard("io.open.absolute_path"));
        }
        let mut directory = Self(File::open("/").map_err(|e| invalid_io("io.open.root", e))?);
        for part in path.components() {
            let observed = match part {
                Component::RootDir => ImportNativePart::Root,
                Component::Normal(name) => ImportNativePart::Normal(name),
                _ => ImportNativePart::Other,
            };
            match import_directory_step(observed) {
                ImportDirectoryStep::KeepRoot => {}
                ImportDirectoryStep::Open(name) => {
                    directory = directory
                        .child(
                            name.to_str()
                                .ok_or_else(|| invalid_guard("io.open.utf8_component"))?,
                        )?
                        .ok_or_else(|| invalid_guard("io.open.existing_component"))?;
                }
                ImportDirectoryStep::Refuse => {
                    return Err(invalid_guard("io.open.normal_component"));
                }
            }
        }
        Ok(directory)
    }

    pub(crate) fn identity(&self) -> Result<Identity> {
        self.0
            .metadata()
            .map(Identity::from)
            .map_err(|e| invalid_io("io.identity.fstat", e))
    }

    pub(crate) fn child(&self, name: &str) -> Result<Option<Self>> {
        self.open_at(name, libc::O_DIRECTORY)
            .map(|file| file.map(Self))
    }

    pub(crate) fn open_file(&self, name: &str) -> Result<Option<File>> {
        self.open_at(name, 0)
    }

    pub(super) fn open_at(&self, name: &str, flags: i32) -> Result<Option<File>> {
        match import_component(name.as_bytes()) {
            ImportComponent::Accepted => {}
            ImportComponent::SingleNameRequired => {
                return Err(invalid_guard("io.open_at.single_component"));
            }
            ImportComponent::NullByte => {
                return Err(invalid_guard("io.open_at.nul_free_component"));
            }
        }
        let name =
            CString::new(name).map_err(|_| invalid_guard("io.open_at.nul_free_component"))?;
        // SAFETY: borrowed directory fd and NUL-terminated component remain live.
        let fd = unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                name.as_ptr(),
                import_open_flags(OPEN_FLAGS, ImportOpen::Child(flags)),
            )
        };
        let Some(fd) = import_open_descriptor(fd) else {
            let error = std::io::Error::last_os_error();
            return if error.kind() == std::io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(invalid_io("io.open_at.openat", error))
            };
        };
        // SAFETY: openat returned a new owned descriptor.
        Ok(Some(unsafe { File::from_raw_fd(fd) }))
    }

    pub(crate) fn names(&self, budget: &mut Budget) -> Result<Vec<String>> {
        // Opening "." creates an independent enumeration offset. dup() would
        // share the original descriptor's offset across a repeated scan.
        let dot = c".";
        // SAFETY: both descriptor and C string are valid for this call.
        let fd = unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                dot.as_ptr(),
                import_open_flags(OPEN_FLAGS, ImportOpen::Enumeration(libc::O_DIRECTORY)),
            )
        };
        let fd = import_open_descriptor(fd)
            .ok_or_else(|| invalid_io("io.names.openat", std::io::Error::last_os_error()))?;
        // SAFETY: fdopendir takes ownership only on success.
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let error = std::io::Error::last_os_error();
            // SAFETY: failure left fd owned here.
            if unsafe { libc::close(fd) } != 0 {
                tracing::error!(
                    phase = "open_directory_stream",
                    "held ledger import descriptor cleanup failed"
                );
            }
            return Err(invalid_io("io.names.fdopendir", error));
        }
        struct Stream(*mut libc::DIR);
        impl Drop for Stream {
            fn drop(&mut self) {
                // SAFETY: this stream is owned here and closed exactly once.
                if unsafe { libc::closedir(self.0) } != 0 {
                    tracing::error!(
                        phase = "read_directory_stream",
                        "held ledger import directory cleanup failed"
                    );
                }
            }
        }
        let stream = Stream(stream);
        let mut names = Vec::new();
        loop {
            // Distinguish EOF from a read failure on both supported Unix hosts.
            set_errno(0);
            // SAFETY: the stream is owned for this loop; copy d_name before the next call.
            let entry = unsafe { libc::readdir(stream.0) };
            if entry.is_null() {
                let error = std::io::Error::last_os_error();
                if !import_directory_ended(error.raw_os_error()) {
                    return Err(invalid_io("io.names.readdir", error));
                }
                break;
            }
            // SAFETY: readdir supplies a NUL-terminated d_name.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }
                .to_str()
                .map_err(|_| invalid())?;
            if import_directory_skips(name.as_bytes()) {
                continue;
            }
            budget.entry(name.len())?;
            names.push(name.to_owned());
        }
        names.sort();
        Ok(names)
    }

    pub(crate) fn read(
        &self,
        name: &str,
        maximum: u64,
        budget: &mut Budget,
    ) -> Result<(Identity, Vec<u8>)> {
        self.read_checked(name, maximum, budget, false)
    }

    pub(crate) fn read_only_record(
        &self,
        name: &str,
        maximum: u64,
        budget: &mut Budget,
    ) -> Result<(Identity, Vec<u8>)> {
        self.read_checked(name, maximum, budget, true)
    }

    // formal: core — Apply the requested mount observation and exact bounded descriptor read. | ledger_import_io::import_read_probe
    fn read_checked(
        &self,
        name: &str,
        maximum: u64,
        budget: &mut Budget,
        read_only: bool,
    ) -> Result<(Identity, Vec<u8>)> {
        let mut file = self.open_at(name, 0)?.ok_or_else(changed)?;
        if read_only && !mounted_read_only(&file)? {
            return Err(invalid());
        }
        let metadata = file
            .metadata()
            .map_err(|e| invalid_io("io.read.fstat", e))?;
        if !import_owned_file(
            metadata.is_file(),
            metadata.len(),
            maximum,
            metadata.uid(),
            unsafe { libc::geteuid() },
        ) {
            return Err(invalid_guard("io.read.owned_bounded_regular_file"));
        }
        let before = Identity::from(metadata);
        budget.file(before.bytes)?;
        let mut bytes = Vec::with_capacity(usize::try_from(before.bytes).map_err(|_| invalid())?);
        (&mut file)
            .take(import_read_probe(maximum).ok_or_else(invalid)?)
            .read_to_end(&mut bytes)
            .map_err(|e| invalid_io("io.read.read_to_end", e))?;
        if !import_read_size_matches(bytes.len() as u64, before.bytes)
            || !import_file_identity_matches(
                &before,
                &Identity::from(
                    file.metadata()
                        .map_err(|e| invalid_io("io.read.retained_fstat", e))?,
                ),
            )
        {
            return Err(changed());
        }
        // A replaced directory entry must not silently be attributed to the old handle.
        let current = self.open_at(name, 0)?.ok_or_else(changed)?;
        if !import_file_identity_matches(
            &before,
            &Identity::from(
                current
                    .metadata()
                    .map_err(|e| invalid_io("io.read.current_fstat", e))?,
            ),
        ) {
            return Err(changed());
        }
        budget.check()?;
        Ok((before, bytes))
    }
}

fn set_errno(value: i32) {
    // SAFETY: each platform accessor returns this thread's errno pointer.
    #[cfg(target_os = "linux")]
    unsafe {
        *libc::__errno_location() = value;
    }
    #[cfg(target_os = "macos")]
    unsafe {
        *libc::__error() = value;
    }
}

// formal: core — Read the native mount result and interpret the platform's read-only flag. | ledger_import_io::import_mount_flag
pub(crate) fn mounted_read_only(file: &File) -> Result<bool> {
    let mut status = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: file owns a live descriptor and fstatvfs initializes status on success.
    if unsafe { libc::fstatvfs(file.as_raw_fd(), status.as_mut_ptr()) } != 0 {
        return Err(invalid_io(
            "io.mount.fstatvfs",
            std::io::Error::last_os_error(),
        ));
    }
    // SAFETY: the successful call initialized status.
    Ok(import_mount_flag(
        unsafe { status.assume_init() }.f_flag as u64,
        libc::ST_RDONLY as u64,
    ))
}

impl Directory {
    pub(crate) fn mounted_read_only(&self) -> Result<bool> {
        mounted_read_only(&self.0)
    }
}

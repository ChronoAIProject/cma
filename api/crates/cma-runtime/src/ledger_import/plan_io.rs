//! Create-only, descriptor-relative output. Never open a source file for writing.
use std::ffi::CString;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::io::Directory;
use super::{capacity_at_least, changed, invalid};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use cma_runtime::held_storage_rules::same_held_file;
use cma_runtime::ledger_archive_rules::{archive_entry, archive_opened_descriptor, ArchiveEntry};
use cma_runtime::retirement_stage_rules::{
    artifact_directory_created, manifest_capacity_error, retirement_private_directory,
    stage_remaining_bytes, ManifestWriteError,
};

pub(super) struct Archive {
    directory: Directory,
    parent: Directory,
    path: PathBuf,
    identity: (u64, u64),
    isolation: super::isolation::Proof,
}

impl Archive {
    // formal: core — Open the archive through the checked private directory admission. | retirement_stage_rules::retirement_private_directory
    pub(super) fn create(config: &RuntimeConfig, path: &Path) -> Result<Self> {
        Self::create_protected(config, path, None)
    }

    pub(super) fn create_protected(
        config: &RuntimeConfig,
        path: &Path,
        plan: Option<&Path>,
    ) -> Result<Self> {
        let mut roots = vec![
            config.home.as_path(),
            config.state_root.as_path(),
            config.checkpoint_root.as_path(),
        ];
        roots.extend(plan);
        let isolation = super::isolation::Proof::new(&roots)?;
        let parent = isolation.parent(path)?;
        let name = path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(invalid)?;
        let name_c = CString::new(name).map_err(|_| invalid())?;
        // SAFETY: the parent fd and one NUL-terminated component are live.
        let status = unsafe { libc::mkdirat(parent.0.as_raw_fd(), name_c.as_ptr(), 0o700) };
        if !artifact_directory_created(status) {
            return Err(storage());
        }
        parent.0.sync_all().map_err(|_| storage())?;
        let directory = parent.child(name)?.ok_or_else(changed)?;
        let metadata = directory.0.metadata().map_err(|_| storage())?;
        if !retirement_private_directory(metadata.mode(), metadata.uid(), unsafe {
            libc::geteuid()
        }) {
            return Err(invalid());
        }
        let identity = (metadata.dev(), metadata.ino());
        let result = Self {
            directory,
            parent,
            path: path.into(),
            identity,
            isolation,
        };
        result.verify()?;
        Ok(result)
    }

    // formal: core — Create the fixed database child only on a successful native mkdirat. | retirement_stage_rules::artifact_directory_created
    pub(super) fn database(&self) -> Result<Directory> {
        self.verify()?;
        // SAFETY: the held archive directory and fixed component remain live.
        let status =
            unsafe { libc::mkdirat(self.directory.0.as_raw_fd(), c"database".as_ptr(), 0o700) };
        if !artifact_directory_created(status) {
            return Err(storage());
        }
        self.directory.0.sync_all().map_err(|_| storage())?;
        let directory = self.directory.child("database")?.ok_or_else(changed)?;
        self.verify()?;
        Ok(directory)
    }

    pub(super) fn verify_database(&self, expected: &Directory) -> Result<()> {
        self.verify()?;
        let actual = self
            .directory
            .child("database")?
            .ok_or_else(changed)?
            .identity()?;
        let expected = expected.identity()?;
        if !same_held_file(
            (actual.device, actual.inode),
            (expected.device, expected.inode),
        ) {
            return Err(changed());
        }
        Ok(())
    }

    // formal: core — Send the requested name to the archive entry gate with a fixed successful verification callback. | ledger_archive_rules::archive_entry
    pub(super) fn write(
        &self,
        name: &str,
        write: impl FnOnce(&mut File) -> Result<()>,
    ) -> Result<()> {
        self.write_verified(name, write, || Ok(()))
    }

    // formal: core — Reject invalid components and route only completion descriptors to final-name publication. | ledger_archive_rules::archive_entry
    fn write_verified(
        &self,
        name: &str,
        write: impl FnOnce(&mut File) -> Result<()>,
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.verify()?;
        match archive_entry(name.as_bytes()) {
            ArchiveEntry::Invalid => return Err(invalid()),
            ArchiveEntry::Completion => {
                return super::publication::write(
                    &self.directory.0,
                    name,
                    write,
                    || {
                        self.verify()?;
                        verify()
                    },
                    |_| Ok(()),
                );
            }
            ArchiveEntry::Ordinary => {}
        }
        let name = CString::new(name).map_err(|_| invalid())?;
        // Ordinary copies/manifests remain inspectable after failure; only the
        // independently published completion descriptors qualify the artifact.
        let fd = unsafe {
            libc::openat(
                self.directory.0.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        let fd = archive_opened_descriptor(fd).ok_or_else(storage)?;
        // SAFETY: successful exclusive creation returned an owned descriptor.
        let mut file = unsafe { File::from_raw_fd(fd) };
        write(&mut file)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o400))
            .map_err(|_| storage())?;
        file.sync_all().map_err(|_| storage())?;
        self.directory.0.sync_all().map_err(|_| storage())?;
        self.verify()?;
        verify()
    }

    // formal: core — Write the supplied bytes through the archive entry gate. | ledger_archive_rules::archive_entry
    pub(super) fn bytes(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.write(name, |file| file.write_all(bytes).map_err(|_| storage()))
    }

    // formal: core — Apply the original manifest byte ceiling and exact capacity classification. | retirement_stage_rules::manifest_capacity_error
    pub(super) fn json(&self, name: &str, value: &impl serde::Serialize) -> Result<String> {
        self.json_bounded(name, value, 24 * 1024 * 1024)
    }

    // formal: core — Publish the fixed ready descriptor through the bounded manifest writer. | retirement_stage_rules::manifest_capacity_error
    pub(super) fn ready(
        &self,
        value: &impl serde::Serialize,
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<String> {
        self.json_verified("ready.json", value, 24 * 1024 * 1024, verify)
    }

    // formal: core — Preserve the requested bound and fixed successful verification callback. | retirement_stage_rules::manifest_capacity_error
    pub(super) fn json_bounded(
        &self,
        name: &str,
        value: &impl serde::Serialize,
        maximum: u64,
    ) -> Result<String> {
        self.json_verified(name, value, maximum, || Ok(()))
    }

    fn json_verified(
        &self,
        name: &str,
        value: &impl serde::Serialize,
        maximum: u64,
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<String> {
        let mut digest = Sha256::new();
        struct HashWriter<'a> {
            file: &'a mut File,
            digest: &'a mut Sha256,
            remaining: u64,
        }
        impl Write for HashWriter<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                if stage_remaining_bytes(self.remaining, bytes.len() as u64).is_none() {
                    return Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge));
                }
                let length = self.file.write(bytes)?;
                self.digest.update(&bytes[..length]);
                self.remaining = stage_remaining_bytes(self.remaining, length as u64)
                    .expect("file write fits the checked manifest budget");
                Ok(length)
            }
            // formal: no decision — Forward the held file's flush result.
            fn flush(&mut self) -> std::io::Result<()> {
                self.file.flush()
            }
        }
        self.write_verified(
            name,
            |file| {
                serde_json::to_writer(
                    HashWriter {
                        file,
                        digest: &mut digest,
                        remaining: maximum,
                    },
                    value,
                )
                .map_err(|error| {
                    let kind = match error.io_error_kind() {
                        Some(std::io::ErrorKind::FileTooLarge) => ManifestWriteError::FileTooLarge,
                        _ => ManifestWriteError::Other,
                    };
                    match manifest_capacity_error(kind, maximum) {
                        Some(minimum) => capacity_at_least("manifest_bytes", minimum),
                        None => storage(),
                    }
                })
            },
            verify,
        )?;
        Ok(crate::command::hex(&digest.finalize()))
    }

    // formal: core — Compare both live directory pairs with the original archive and parent observations. | held_storage_rules::same_held_file
    pub(super) fn verify(&self) -> Result<()> {
        let directory = Directory::open(&self.path)?;
        let metadata = directory.0.metadata().map_err(|_| storage())?;
        if !same_held_file(self.identity, (metadata.dev(), metadata.ino())) {
            return Err(changed());
        }
        let parent = self.isolation.parent(&self.path)?;
        let original = self.parent.identity()?;
        let current = parent.identity()?;
        if !same_held_file(
            (original.device, original.inode),
            (current.device, current.inode),
        ) {
            return Err(changed());
        }
        Ok(())
    }
}

pub(super) fn storage() -> RuntimeError {
    RuntimeError::rejected(
        "mutation_ledger_storage_hold",
        "runtime mutation ledger storage requires verification",
    )
}

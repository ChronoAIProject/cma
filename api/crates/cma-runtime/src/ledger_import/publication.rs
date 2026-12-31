//! Final names never expose unsynced contents. Failed publication is neutralized
//! through the owned descriptor; cleanup never deletes an untrusted entry.
use std::ffi::CString;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::PermissionsExt;

use cma_runtime::ledger_archive_rules::{
    archive_barriers, archive_entry, archive_rename_succeeded, archive_temporary,
    archive_withdrawal, ArchiveBarrier, ArchiveEntry, ArchiveTemporary, ArchiveWithdrawal,
};
use sha2::{Digest, Sha256};

use super::{invalid, plan_io::storage};
use crate::failure::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    FileSync,
    Rename,
    FinalSync,
    DirectorySync,
    Verify,
    Neutralize,
    NeutralizeSync,
}

// formal: core — Apply the proved publication barriers and withdraw only the owned descriptor after a failure. | ledger_archive_rules::archive_barriers
pub(super) fn write(
    directory: &File,
    name: &str,
    write: impl FnOnce(&mut File) -> Result<()>,
    verify: impl FnOnce() -> Result<()>,
    mut step: impl FnMut(Step) -> Result<()>,
) -> Result<()> {
    if matches!(archive_entry(name.as_bytes()), ArchiveEntry::Invalid) {
        return Err(invalid());
    }
    let name = CString::new(name).map_err(|_| invalid())?;
    let (mut file, temp) = temporary(directory, &name)?;
    let result = (|| {
        write(&mut file)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o400))
            .map_err(|_| storage())?;
        for barrier in archive_barriers() {
            match barrier {
                ArchiveBarrier::FileSync => {
                    step(Step::FileSync)?;
                    file.sync_all().map_err(|_| storage())?;
                }
                ArchiveBarrier::Rename => {
                    step(Step::Rename)?;
                    rename(directory, &temp, &name)?;
                }
                ArchiveBarrier::FinalSync => {
                    step(Step::FinalSync)?;
                    file.sync_all().map_err(|_| storage())?;
                }
                ArchiveBarrier::DirectorySync => {
                    step(Step::DirectorySync)?;
                    directory.sync_all().map_err(|_| storage())?;
                }
            }
        }
        step(Step::Verify)?;
        verify()
    })();
    if let Some((original, operations)) = archive_withdrawal(result) {
        // Keep cleanup on the owned descriptor, even after a rename or replacement.
        for operation in operations {
            match operation {
                ArchiveWithdrawal::Neutralize => {
                    if let Err(error) =
                        step(Step::Neutralize).and_then(|()| file.set_len(0).map_err(|_| storage()))
                    {
                        tracing::error!(code = %error.code, phase = "neutralize_descriptor", "ledger publication cleanup failed");
                    }
                }
                ArchiveWithdrawal::FileSync => {
                    if let Err(error) = step(Step::NeutralizeSync)
                        .and_then(|()| file.sync_all().map_err(|_| storage()))
                    {
                        tracing::error!(code = %error.code, phase = "persist_neutralization", "ledger publication cleanup failed");
                    }
                }
                ArchiveWithdrawal::DirectorySync => {
                    if directory.sync_all().is_err() {
                        tracing::error!(
                            phase = "persist_withdrawal",
                            "ledger publication cleanup failed"
                        );
                    }
                }
            }
        }
        return Err(original);
    }
    Ok(())
}

// formal: core — Use the exact opened descriptor or retry only a native collision before the last slot. | ledger_archive_rules::archive_temporary
fn temporary(directory: &File, name: &CString) -> Result<(File, CString)> {
    // An interrupted writer may leave its inode behind. Exclusive creation
    // lets a retry use the next deterministic name without touching that file.
    let digest = Sha256::digest(name.as_bytes());
    for index in 0..256 {
        let candidate =
            CString::new(format!(".publish-{digest:x}-{index}.tmp")).map_err(|_| invalid())?;
        // SAFETY: the descriptor and one NUL-terminated component are live.
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                candidate.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        let errno = std::io::Error::last_os_error().raw_os_error();
        // POSIX openat reports EEXIST for an occupied exclusive-create target.
        match archive_temporary(index, fd, errno, libc::EEXIST) {
            ArchiveTemporary::Opened(fd) => {
                // SAFETY: successful exclusive open returns an owned descriptor.
                return Ok((unsafe { File::from_raw_fd(fd) }, candidate));
            }
            ArchiveTemporary::Retry => {}
            ArchiveTemporary::Hold => return Err(storage()),
        }
    }
    Err(storage())
}

// formal: core — Interpret the platform's exclusive rename status without altering its operation. | ledger_archive_rules::archive_rename_succeeded
fn rename(directory: &File, from: &CString, to: &CString) -> Result<()> {
    let fd = directory.as_raw_fd();
    // SAFETY: descriptor and both component strings remain live. Never replace.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            fd,
            from.as_ptr(),
            fd,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let result =
        unsafe { libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL) };
    if archive_rename_succeeded(result as i64) {
        Ok(())
    } else {
        Err(storage())
    }
}

#[cfg(test)]
#[path = "publication_tests.rs"]
mod tests;

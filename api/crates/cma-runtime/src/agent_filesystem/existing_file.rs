//! Replacing file contents can preserve mode only for the same access principals.
use std::{
    fs::File,
    io::{self, Seek as _, SeekFrom},
    mem::MaybeUninit,
    os::fd::AsRawFd as _,
};

use cma_runtime::enforcement::{self, FileObservation, FileSecurity};
use cma_runtime::filesystem_rules::{
    descriptor_effect_succeeded, descriptor_file_version_matches, descriptor_identity_matches,
    descriptor_publish_mode, descriptor_rename_source, descriptor_restore_mode, descriptor_stage_owner,
    descriptor_staging_policy,
};

use super::io::{open_at, read_held_regular, rename, stat};
use super::{conflict, digest, io_error, rejected, Result, MAX_AGENT_FILE_BYTES};

pub(super) struct Original {
    descriptor: File,
    metadata: libc::stat,
    directory: libc::stat,
    version: String,
}

impl Original {
    // formal: core — Apply the checked original and held observations before returning the named file and version. | enforcement::same_file_observation
    pub(super) fn open(parent: &File, name: &str, observed: &libc::stat) -> Result<Self> {
        let directory = descriptor_stat(parent)?;
        let descriptor = open_at(parent, name, libc::O_RDONLY, 0)?;
        let metadata = descriptor_stat(&descriptor)?;
        if !same_file(observed, &metadata) {
            return Err(conflict());
        }
        let version = read_digest(&descriptor)?;
        if !same_file(&metadata, &descriptor_stat(&descriptor)?)
            || !same_file(&metadata, &stat(parent, name)?)
        {
            return Err(conflict());
        }
        Ok(Self {
            descriptor,
            metadata,
            directory,
            version,
        })
    }

    // formal: no decision — Borrow the retained version unchanged.
    pub(super) fn digest(&self) -> &str {
        &self.version
    }

    #[allow(clippy::useless_conversion)] // libc mode and link-count widths depend on the platform.
    // formal: core — Validate the original mode and parent ownership before observing parent security and ACL. | filesystem_rules::descriptor_staging_policy
    pub(super) fn require_staging_policy(&self, parent: &File) -> Result<()> {
        // A named stage must stay inaccessible to other writers through rename.
        // SAFETY: geteuid reads only the effective identity of this process.
        let effective_owner = unsafe { libc::geteuid() };
        if !descriptor_staging_policy(
            self.metadata.st_mode.into(),
            self.directory.st_mode.into(),
            self.directory.st_uid,
            effective_owner,
        ) {
            return Err(policy_refused());
        }
        if !same_security(&self.directory, &descriptor_stat(parent)?) {
            return Err(conflict());
        }
        require_no_acl(parent)
    }

    #[allow(clippy::useless_conversion, clippy::unnecessary_cast)] // libc mode widths depend on the platform.
    // formal: core — Revalidate both names before applying the checked access mode to the held stage. | filesystem_rules::descriptor_restore_mode
    pub(super) fn restore_mode(
        &self,
        parent: &File,
        name: &str,
        stage_name: &str,
        stage: &File,
        set_mode: impl FnOnce(&File, libc::mode_t) -> Result<()>,
    ) -> Result<()> {
        self.revalidate(parent, name)?;
        let metadata = self.revalidate_stage(parent, stage_name, stage)?;
        let mode = descriptor_restore_mode(metadata.st_mode.into(), self.metadata.st_mode.into())
            .ok_or_else(policy_refused)?;
        // The rule returns only the original native mode's ordinary access bits.
        set_mode(stage, mode as libc::mode_t)
    }

    #[allow(clippy::useless_conversion)] // libc mode and link-count widths depend on the platform.
    // formal: core — Match the stage mode, version and observations before applying the final descriptor-relative rename. | filesystem_rules::descriptor_publish_mode
    pub(super) fn publish(
        &self,
        parent: &File,
        name: &str,
        stage_name: &str,
        stage: &File,
        content_sha256: &str,
    ) -> Result<()> {
        self.revalidate(parent, name)?;
        let metadata = self.revalidate_stage(parent, stage_name, stage)?;
        if !descriptor_publish_mode(metadata.st_mode.into(), self.metadata.st_mode.into()) {
            return Err(policy_refused());
        }
        if !descriptor_file_version_matches(read_digest(stage)?.as_bytes(), content_sha256.as_bytes())
            || !same_file(&metadata, &descriptor_stat(stage)?)
            || !same_file(
                &metadata,
                &stat(parent, stage_name).map_err(|_| conflict())?,
            )
        {
            return Err(conflict());
        }
        rename(parent, stage_name, name)
    }

    // formal: core — Apply parent and file observation checks, confirm the retained digest and ACLs, then recheck the named entry. | filesystem_rules::descriptor_file_version_matches
    fn revalidate(&self, parent: &File, name: &str) -> Result<()> {
        if !same_security(&self.directory, &descriptor_stat(parent)?)
            || !same_file(&self.metadata, &descriptor_stat(&self.descriptor)?)
            || !descriptor_file_version_matches(
                read_digest(&self.descriptor)?.as_bytes(), self.version.as_bytes(),
            )
        {
            return Err(conflict());
        }
        require_no_acl(parent)?;
        require_no_acl(&self.descriptor)?;
        if !same_file(&self.metadata, &stat(parent, name).map_err(|_| conflict())?) {
            return Err(conflict());
        }
        Ok(())
    }

    #[allow(clippy::useless_conversion)] // libc mode and link-count widths depend on the platform.
    // formal: core — Match the stage type, link count and exact owner before checking ACL and the named observation. | filesystem_rules::descriptor_stage_owner
    fn revalidate_stage(&self, parent: &File, name: &str, stage: &File) -> Result<libc::stat> {
        let metadata = descriptor_stat(stage)?;
        if !descriptor_rename_source(
            metadata.st_mode.into(),
            metadata.st_nlink.into(),
            libc::S_IFMT.into(),
            libc::S_IFREG.into(),
        ) || !descriptor_stage_owner(
            (metadata.st_uid, metadata.st_gid),
            (self.metadata.st_uid, self.metadata.st_gid),
        ) {
            return Err(policy_refused());
        }
        require_no_acl(stage)?;
        if !same_file(&metadata, &stat(parent, name).map_err(|_| conflict())?) {
            return Err(conflict());
        }
        Ok(metadata)
    }
}

// formal: no decision — Copy the device, inode, user, group and mode from the native descriptor metadata.
fn file_security(metadata: &libc::stat) -> FileSecurity {
    FileSecurity {
        device: metadata.st_dev.into(),
        inode: metadata.st_ino,
        uid: metadata.st_uid,
        gid: metadata.st_gid,
        mode: metadata.st_mode.into(),
    }
}

// formal: no decision — Copy the exact stat identity, size and times into a plain observation.
fn file_observation(metadata: &libc::stat) -> FileObservation {
    FileObservation {
        security: file_security(metadata),
        links: metadata.st_nlink.into(),
        size: metadata.st_size,
        modified: (metadata.st_mtime, metadata.st_mtime_nsec),
        changed: (metadata.st_ctime, metadata.st_ctime_nsec),
    }
}

// formal: core — Compare the actual native descriptor security observations. | enforcement::same_file_security
fn same_security(before: &libc::stat, after: &libc::stat) -> bool {
    enforcement::same_file_security(file_security(before), file_security(after))
}

// formal: core — Compare the actual native file observations. | enforcement::same_file_observation
fn same_file(before: &libc::stat, after: &libc::stat) -> bool {
    enforcement::same_file_observation(file_observation(before), file_observation(after))
}

// formal: core — Reopen the original parent name and compare the retained and current descriptor observations. | enforcement::same_file_security
pub(super) fn check_parent_binding(root: &File, path: &str, retained: &File) -> Result<()> {
    let (current, _) = super::io::parent(root, path, false).map_err(|_| conflict())?;
    if !same_security(&descriptor_stat(retained)?, &descriptor_stat(&current)?) {
        return Err(conflict());
    }
    Ok(())
}

// formal: core — Read the held descriptor from its start with the checked byte bound before hashing its returned bytes. | filesystem_rules::descriptor_file_size_allowed
fn read_digest(mut descriptor: &File) -> Result<String> {
    descriptor.seek(SeekFrom::Start(0)).map_err(io_error)?;
    Ok(digest(&read_held_regular(
        descriptor,
        MAX_AGENT_FILE_BYTES,
    )?))
}

// formal: core — Read the descriptor buffer only after the checked native success status. | filesystem_rules::descriptor_effect_succeeded
fn descriptor_stat(descriptor: &File) -> Result<libc::stat> {
    let mut metadata = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: the descriptor and writable stat buffer remain live for the call.
    let status = unsafe { libc::fstat(descriptor.as_raw_fd(), metadata.as_mut_ptr()) };
    if !descriptor_effect_succeeded(status.into()) {
        return Err(io_error(io::Error::last_os_error()));
    }
    // SAFETY: a successful fstat initialized the buffer.
    Ok(unsafe { metadata.assume_init() })
}

// formal: core — Apply the original caller-supplied mode and require the native success status. | filesystem_rules::descriptor_effect_succeeded
pub(super) fn set_mode(stage: &File, mode: libc::mode_t) -> Result<()> {
    // SAFETY: stage is the live owned staging descriptor. The caller passes
    // the authorized original's ordinary access bits.
    let status = unsafe { libc::fchmod(stage.as_raw_fd(), mode) };
    if !descriptor_effect_succeeded(status.into()) {
        return Err(io_error(io::Error::last_os_error()));
    }
    Ok(())
}

#[allow(clippy::unnecessary_cast)] // libc device and inode widths depend on the platform.
// formal: core — Read both original descriptors and unlink only the matching device and inode. | filesystem_rules::descriptor_identity_matches
pub(super) fn cleanup_stage(parent: &File, name: &str, stage: &File) -> Result<()> {
    let metadata = descriptor_stat(stage)?;
    let current = stat(parent, name)?;
    if descriptor_identity_matches(
        metadata.st_dev as u64,
        metadata.st_ino as u64,
        current.st_dev as u64,
        current.st_ino as u64,
    ) {
        super::io::unlink(parent, name, false)?;
    }
    Ok(())
}

fn policy_refused() -> crate::failure::RuntimeError {
    rejected("cannot preserve existing file access policy")
}

#[cfg(target_os = "linux")]
// formal: core — Preserve the native ACL observation and require Linux ENODATA through the existing rule. | enforcement::acl_absent
fn require_no_acl(descriptor: &File) -> Result<()> {
    // SAFETY: a zero-length query requires no output buffer. The held file
    // descriptor identifies the exact inode whose Linux access ACL is queried.
    let size = unsafe {
        libc::fgetxattr(
            descriptor.as_raw_fd(),
            c"system.posix_acl_access".as_ptr(),
            std::ptr::null_mut(),
            0,
        )
    };
    let errno = io::Error::last_os_error().raw_os_error();
    require_absence(size, errno)
}

// formal: blocked — Map the checked Linux libc ENODATA result into RuntimeError. | acl_absence_contract
#[cfg(target_os = "linux")]
fn require_absence(size: isize, errno: Option<i32>) -> Result<()> {
    if enforcement::acl_absent(size, errno, libc::ENODATA) {
        Ok(())
    } else {
        Err(policy_refused())
    }
}

#[cfg(not(target_os = "linux"))]
// formal: no decision — Always refuse on platforms without the verified ACL query.
fn require_no_acl(_descriptor: &File) -> Result<()> {
    Err(policy_refused())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn requires_an_explicit_no_acl_result() {
        assert!(require_absence(-1, Some(libc::ENODATA)).is_ok());
        for (size, errno) in [
            (0, None),
            (32, None),
            (-1, Some(libc::ENOTSUP)),
            (-1, Some(libc::EACCES)),
            (-1, None),
        ] {
            assert!(require_absence(size, errno).is_err());
        }
    }
}

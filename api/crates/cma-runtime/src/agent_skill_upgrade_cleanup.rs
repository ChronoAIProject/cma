use super::{
    preparation::DirectoryIdentity,
    tree::{directory, open_entry, require_child, require_directory},
};
use crate::{
    agent_filesystem::io as fd,
    agent_skill_install::{io_error, rejected, rename_new_at},
    failure::{Result, RuntimeError},
    workspace_source::trash::{atomic_move_to_trash, OwnedPath},
};
use cma_runtime::skill_custody::{isolation_intact, missing_entry};
use cma_runtime::skill_recovery::unlinked;
use std::{fs::File, io as std_io, os::fd::AsRawFd as _, path::Path};

// formal: core — Check source custody and destination absence before rename, then roll back a missing or changed descriptor. | skill_custody::isolation_intact
pub(super) fn isolate(
    root: &Path,
    from: &File,
    name: &str,
    to: &File,
    isolated: &str,
    expected: DirectoryIdentity,
) -> Result<bool> {
    let Some(directory) = open_entry(from, name)? else {
        return Ok(false);
    };
    if !expected.matches(root, &directory)? {
        return Ok(false);
    }
    match fd::stat(to, isolated) {
        Ok(_) => {
            return Err(RuntimeError::unavailable(
                "agent_skill_install_unavailable",
                "skill cleanup isolation is occupied",
            ))
        }
        Err(error) if missing_entry(&error.code) => {}
        Err(error) => return Err(error),
    }
    let rename = |from: &File, source: &str, to: &File, destination: &str| {
        rename_new_at(
            from.as_raw_fd(),
            Path::new(source),
            to.as_raw_fd(),
            Path::new(destination),
        )
        .map_err(io_error)
    };
    rename(from, name, to, isolated)?;
    let observed = open_entry(to, isolated)?;
    let observed = observed
        .as_ref()
        .map(DirectoryIdentity::from_file)
        .transpose()?
        .map(|DirectoryIdentity(device, inode)| (device, inode));
    let DirectoryIdentity(device, inode) = DirectoryIdentity::from_file(&directory)?;
    if !isolation_intact(observed, (device, inode)) {
        rename(to, isolated, from, name)?;
        return Err(rejected("skill cleanup entry changed before isolation"));
    }
    from.sync_all().map_err(io_error)?;
    to.sync_all().map_err(io_error)?;
    Ok(true)
}

/// Transfer the original inode to the bounded scavenger on its own volume.
// formal: core — Require both held descriptors and an on-volume identity before the trash transfer. | skill_custody::volume_directory
pub(super) fn queue_tree(
    root: &Path,
    parent_path: &Path,
    parent: &File,
    name: &str,
    owned: &File,
    operation: &str,
) -> Result<()> {
    require_directory(&directory(parent_path)?, parent)?;
    require_child(parent, name, owned)?;
    let metadata = DirectoryIdentity::on_volume(root, owned)?;
    let target = OwnedPath::expected(root, &parent_path.join(name), (metadata.0, metadata.1))?;
    atomic_move_to_trash(root, &target, operation)
}

// formal: core — Treat only zero from descriptor-relative unlink as success. | skill_recovery::unlinked
pub(super) fn unlink(parent: &File, name: &str, flags: i32) -> Result<()> {
    let name = std::ffi::CString::new(name)
        .map_err(std_io::Error::other)
        .map_err(io_error)?;
    // SAFETY: unlinkat addresses one entry under the retained descriptor and never follows links.
    let status = unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) };
    if unlinked(status) {
        Ok(())
    } else {
        Err(io_error(std_io::Error::last_os_error()))
    }
}

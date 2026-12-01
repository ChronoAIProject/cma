use super::{preparation::DirectoryIdentity, tree::open_entry};
use crate::{
    agent_filesystem::io as fd,
    agent_skill_install::{io_error, rejected, rename_new_at},
    failure::{Result, RuntimeError},
};
use std::{fs::File, io as std_io, os::fd::AsRawFd as _, path::Path};

pub(super) fn isolate(
    from: &File,
    name: &str,
    to: &File,
    isolated: &str,
    expected: DirectoryIdentity,
) -> Result<bool> {
    let Some(directory) = open_entry(from, name)? else {
        return Ok(false);
    };
    if DirectoryIdentity::from_file(&directory)? != expected {
        return Ok(false);
    }
    match fd::stat(to, isolated) {
        Ok(_) => {
            return Err(RuntimeError::unavailable(
                "agent_skill_install_unavailable",
                "skill cleanup isolation is occupied",
            ))
        }
        Err(error) if error.code == "file_not_found" => {}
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
    if observed
        .as_ref()
        .map(DirectoryIdentity::from_file)
        .transpose()?
        != Some(expected)
    {
        rename(to, isolated, from, name)?;
        return Err(rejected("skill cleanup entry changed before isolation"));
    }
    from.sync_all().map_err(io_error)?;
    to.sync_all().map_err(io_error)?;
    Ok(true)
}

pub(super) fn reclaim(parent: &File, name: &str, expected: DirectoryIdentity) -> Result<bool> {
    if let Some(directory) = open_entry(parent, name)? {
        if DirectoryIdentity::from_file(&directory)? != expected {
            return Ok(false);
        }
        remove_tree(parent, name, &directory, 0)?;
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn remove_tree(parent: &File, name: &str, directory: &File, depth: usize) -> Result<()> {
    if depth >= 128 {
        return Err(rejected("skill cleanup exceeded directory depth"));
    }
    let Some(named) = open_entry(parent, name)? else {
        return Err(rejected("isolated skill directory disappeared"));
    };
    if DirectoryIdentity::from_file(&named)? != DirectoryIdentity::from_file(directory)? {
        return Err(rejected("isolated skill directory changed"));
    }
    for child in fd::names(&named)? {
        if let Some(subdirectory) = open_entry(&named, &child)? {
            remove_tree(&named, &child, &subdirectory, depth + 1)?;
        } else {
            unlink(&named, &child, 0)?;
        }
    }
    unlink(parent, name, libc::AT_REMOVEDIR)?;
    parent.sync_all().map_err(io_error)
}

pub(super) fn unlink(parent: &File, name: &str, flags: i32) -> Result<()> {
    let name = std::ffi::CString::new(name)
        .map_err(std_io::Error::other)
        .map_err(io_error)?;
    // SAFETY: unlinkat addresses one entry under the retained descriptor and never follows links.
    if unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) } == 0 {
        Ok(())
    } else {
        Err(io_error(std_io::Error::last_os_error()))
    }
}

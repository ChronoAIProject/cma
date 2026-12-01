//! Refuse ambiguous or unsafe restored paths before any reconciliation effect.
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::fs_durability;

use crate::failure::{Result, RuntimeError};
use crate::paths::{path_is_directory, safe_component};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    Absent,
    Original,
    Successor,
}

pub(crate) fn inspect_live(home: &Path, workspace_id: &str, name: &str) -> Result<Presence> {
    safe_component(workspace_id, "workspace id")?;
    safe_component(name, "workspace name")?;
    if !path_is_directory(home) {
        return Err(unsafe_path());
    }
    let path = home.join(name);
    if !directory_if_present(&path)? {
        return Ok(Presence::Absent);
    }
    match workspace_identity(&path)? == workspace_id {
        true => Ok(Presence::Original),
        false => Ok(Presence::Successor),
    }
}

pub(crate) fn inspect(home: &Path, workspace_id: &str, name: &str) -> Result<Presence> {
    inspect_location(home, workspace_id, name).map(|(presence, _)| presence)
}

pub(crate) fn inspect_location(
    home: &Path,
    workspace_id: &str,
    name: &str,
) -> Result<(Presence, Option<PathBuf>)> {
    safe_component(workspace_id, "workspace id")?;
    safe_component(name, "workspace name")?;
    if !path_is_directory(home) {
        return Err(unsafe_path());
    }
    let cma = home.join(".cma");
    directory_if_present(&cma)?;
    let preparing = cma.join("preparing");
    let removing = cma.join("removing");
    directory_if_present(&preparing)?;
    directory_if_present(&removing)?;
    let paths = [
        home.join(name),
        preparing.join(workspace_id),
        removing.join(workspace_id),
    ];
    let mut found = None;
    for (index, path) in paths.iter().enumerate() {
        if !directory_if_present(path)? {
            continue;
        }
        if found.is_some() {
            return Err(RuntimeError::rejected(
                "workspace_incarnation_ambiguous",
                "multiple published, staged or quarantined Workspace directories exist",
            ));
        }
        let identity = workspace_identity(path)?;
        found = Some(if identity == workspace_id {
            (Presence::Original, Some(path.to_owned()))
        } else if index == 0 {
            (Presence::Successor, None)
        } else {
            return Err(unsafe_path());
        });
    }
    Ok(found.unwrap_or((Presence::Absent, None)))
}

fn workspace_identity(path: &Path) -> Result<String> {
    for directory in [path.join(".git"), path.join(".git/info")] {
        if !path_is_directory(&directory) {
            return Err(unsafe_path());
        }
    }
    let marker = path.join(".git/info/cma-workspace-id");
    let metadata = std::fs::symlink_metadata(&marker).map_err(|_| unsafe_path())?;
    if !metadata.is_file() || metadata.len() > 64 {
        return Err(unsafe_path());
    }
    let identity = std::fs::read_to_string(marker).map_err(|_| unsafe_path())?;
    safe_component(&identity, "Workspace identity marker")?;
    Ok(identity)
}

fn directory_if_present(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(unsafe_path()),
    }
}

fn unsafe_path() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_removal_path_unsafe",
        "Workspace removal requires exact real directories and a regular immutable identity marker",
    )
}

pub(crate) fn trash_root(home: &Path) -> Result<PathBuf> {
    if !fs::symlink_metadata(home).map_err(trash_io_error)?.is_dir() {
        return Err(trash_identity_error());
    }
    let root = home.join(".trash");
    match fs::symlink_metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs_durability::create_dir(&root) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(trash_io_error(error)),
            }
        }
        Err(error) => return Err(trash_io_error(error)),
        Ok(_) => {}
    }
    checked_directory(home, Path::new(".trash"))?;
    Ok(root)
}

pub(crate) fn checked_directory(home: &Path, relative: &Path) -> Result<fs::Metadata> {
    let home_metadata = fs::symlink_metadata(home).map_err(trash_io_error)?;
    if !home_metadata.is_dir() {
        return Err(trash_identity_error());
    }
    let mut actual = home_metadata;
    let mut path = home.to_path_buf();
    let device = actual.dev();
    let mount = fs_durability::mount_identity(home).map_err(trash_io_error)?;
    for part in relative.components() {
        if !matches!(part, std::path::Component::Normal(_)) {
            return Err(trash_identity_error());
        }
        path.push(part);
        actual = fs::symlink_metadata(&path).map_err(trash_io_error)?;
        if !actual.is_dir()
            || actual.dev() != device
            || fs_durability::mount_identity(&path).map_err(trash_io_error)? != mount
        {
            return Err(trash_identity_error());
        }
    }
    Ok(actual)
}

pub(crate) fn validate_tree(path: &Path, device: u64, mount: u64) -> Result<()> {
    let mut pending = vec![path.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).map_err(trash_io_error)? {
            let entry = entry.map_err(trash_io_error)?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(trash_io_error)?;
            if metadata.dev() != device
                || fs_durability::mount_identity(&entry.path()).map_err(trash_io_error)? != mount
            {
                return Err(trash_identity_error());
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(())
}

pub(crate) fn trash_identity_error() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_trash_identity_changed",
        "trash requires the exact owned directory on the home filesystem",
    )
}

pub(crate) fn trash_io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_trash_unavailable", error.to_string())
}

pub(crate) fn trash_destination(
    root: &Path,
    relative: &Path,
    (device, inode): (u64, u64),
    operation: &str,
    held: bool,
) -> Result<PathBuf> {
    safe_component(operation, "trash operation ID")?;
    let digest = Sha256::digest(relative.as_os_str().as_encoded_bytes());
    let prefix = if held { "." } else { "" };
    Ok(root.join(format!(
        "{prefix}{operation}-{digest:x}-{device:x}-{inode:x}"
    )))
}

pub(crate) fn sync_move_parents(home: &Path, source_parent: &Path) -> Result<()> {
    fs_durability::sync_directory(source_parent).map_err(trash_io_error)?;
    fs_durability::sync_directory(&trash_root(home)?).map_err(trash_io_error)
}

//! Read and publish private local artifacts for bounded database utilities.
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("private_artifact_spec.rs");

#[derive(Debug, PartialEq, Eq)]
pub struct PrivateArtifactError;

type Result<T> = std::result::Result<T, PrivateArtifactError>;

// formal: blocked — The Unix path and symlink metadata supply the arguments to path_admitted and parent_admitted before opening a file. | private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
pub fn require_parent(path: &Path) -> Result<()> {
    if !path_admitted(path.is_absolute(), path.file_name().is_some()) {
        return Err(PrivateArtifactError);
    }
    let parent = path.parent().ok_or(PrivateArtifactError)?;
    let meta = fs::symlink_metadata(parent).map_err(|_| PrivateArtifactError)?;
    if !parent_admitted(meta.is_dir(), meta.mode()) {
        return Err(PrivateArtifactError);
    }
    Ok(())
}

// formal: blocked — Unix metadata and read operations use input_admitted, same_file, the read_ceiling probe and read_size_admitted in order. | private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
pub fn read(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    require_parent(path)?;
    let before = fs::symlink_metadata(path).map_err(|_| PrivateArtifactError)?;
    if !input_admitted(
        before.is_file(),
        before.mode(),
        before.nlink(),
        before.len(),
        max_bytes,
    ) {
        return Err(PrivateArtifactError);
    }
    let file = fs::File::open(path).map_err(|_| PrivateArtifactError)?;
    let opened = file.metadata().map_err(|_| PrivateArtifactError)?;
    if !same_file((before.dev(), before.ino()), (opened.dev(), opened.ino())) {
        return Err(PrivateArtifactError);
    }
    let mut bytes = Vec::new();
    file.take(read_ceiling(max_bytes))
        .read_to_end(&mut bytes)
        .map_err(|_| PrivateArtifactError)?;
    if !read_size_admitted(bytes.len() as u64, max_bytes) {
        return Err(PrivateArtifactError);
    }
    Ok(bytes)
}

// formal: core — Apply the private create-only settings after checking the parent. | Unix file I/O boundary | Write, sync the file, sync the parent, and truncate then sync on an I/O failure. | private_artifact::private_create_options
pub fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    require_parent(path)?;
    let (write, create_only, mode) = private_create_options();
    let mut file = OpenOptions::new()
        .write(write)
        .create_new(create_only)
        .mode(mode)
        .open(path)
        .map_err(|_| PrivateArtifactError)?;
    let outcome = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::File::open(path.parent().unwrap())?.sync_all());
    if outcome.is_err() {
        let _ = file.set_len(0);
        let _ = file.sync_all();
        return Err(PrivateArtifactError);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures path_admitted_rule(absolute, file_name, result)))]
pub fn path_admitted(absolute: bool, file_name: bool) -> bool {
    absolute && file_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_admitted_rule(directory, mode, result)))]
pub fn parent_admitted(directory: bool, mode: u32) -> bool {
    directory && mode & 0o777 == 0o700
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures input_admitted_rule(regular, mode, links, size, maximum, result)))]
pub fn input_admitted(regular: bool, mode: u32, links: u64, size: u64, maximum: u64) -> bool {
    regular && mode & 0o777 == 0o600 && links == 1 && size <= maximum
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_file_rule(before, opened, result)))]
pub fn same_file(before: (u64, u64), opened: (u64, u64)) -> bool {
    before == opened
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_ceiling_rule(maximum, result)))]
pub fn read_ceiling(maximum: u64) -> u64 {
    maximum.saturating_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_size_admitted_rule(size, maximum, result)))]
pub fn read_size_admitted(size: u64, maximum: u64) -> bool {
    size <= maximum
}

/// Enable writes only on a newly created file, with owner-only read and write bits.
#[cfg_attr(verus_keep_ghost, verus_spec(options => ensures private_create_options_rule(options)))]
pub fn private_create_options() -> (bool, bool, u32) {
    (true, true, 0o600)
}

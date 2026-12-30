//! Read and publish private local artifacts for bounded database utilities.
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[derive(Debug, PartialEq, Eq)]
pub struct PrivateArtifactError;

type Result<T> = std::result::Result<T, PrivateArtifactError>;

pub fn require_parent(path: &Path) -> Result<()> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(PrivateArtifactError);
    }
    let parent = path.parent().ok_or(PrivateArtifactError)?;
    let meta = fs::symlink_metadata(parent).map_err(|_| PrivateArtifactError)?;
    if !meta.is_dir() || meta.mode() & 0o777 != 0o700 {
        return Err(PrivateArtifactError);
    }
    Ok(())
}

pub fn read(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    require_parent(path)?;
    let before = fs::symlink_metadata(path).map_err(|_| PrivateArtifactError)?;
    if !before.is_file()
        || before.mode() & 0o777 != 0o600
        || before.nlink() != 1
        || before.len() > max_bytes
    {
        return Err(PrivateArtifactError);
    }
    let file = fs::File::open(path).map_err(|_| PrivateArtifactError)?;
    let opened = file.metadata().map_err(|_| PrivateArtifactError)?;
    if (before.dev(), before.ino()) != (opened.dev(), opened.ino()) {
        return Err(PrivateArtifactError);
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| PrivateArtifactError)?;
    if bytes.len() as u64 > max_bytes {
        return Err(PrivateArtifactError);
    }
    Ok(bytes)
}

pub fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    require_parent(path)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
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

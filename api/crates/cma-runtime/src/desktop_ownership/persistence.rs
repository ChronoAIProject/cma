use super::*;
use cma_runtime::desktop_custody::{
    desktop_floor_create, desktop_floor_format, desktop_floor_marker_matches,
    desktop_floor_namespace, desktop_floor_owner, desktop_floor_size, FloorCreateObservation,
    FloorCreateStep, DESKTOP_FLOOR_ATTEMPTS as FLOOR_ATTEMPTS, DESKTOP_FLOOR_MARKER as MARKER,
    DESKTOP_FLOOR_READ_BYTES,
};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;

pub(super) fn load(root: &Path) -> Result<Option<Record>> {
    let marker = root.with_extension("activated");
    match std::fs::symlink_metadata(root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return match std::fs::symlink_metadata(marker) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                _ => Err(unavailable()),
            };
        }
        Ok(metadata)
            if desktop_floor_namespace(metadata.is_dir(), metadata.file_type().is_symlink()) => {}
        _ => return Err(unavailable()),
    }
    // Even an empty namespace is an interrupted activation, never legacy.
    if !desktop_floor_marker_matches(&read(&marker)?) {
        return Err(unavailable());
    }
    let record: Record =
        serde_json::from_slice(&read(&root.join("floor.json"))?).map_err(|_| unavailable())?;
    if !desktop_floor_format(record.version)
        || record.owner.validate().is_err()
        || !desktop_floor_owner(
            record.receiver.coordinates(),
            desktop_session(&record.owner),
        )
    {
        return Err(unavailable());
    }
    Ok(Some(record))
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    let file = options.open(path).map_err(|_| unavailable())?;
    if !file.metadata().map_err(|_| unavailable())?.is_file() {
        return Err(unavailable());
    }
    let mut bytes = Vec::new();
    file.take(DESKTOP_FLOOR_READ_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| unavailable())?;
    if !desktop_floor_size(bytes.len() as u64) {
        return Err(unavailable());
    }
    Ok(bytes)
}

pub(super) fn save(root: &Path, record: &Record) -> Result<()> {
    crate::fs_durability::create_dir_all(root).map_err(|_| unavailable())?;
    let metadata = std::fs::symlink_metadata(root).map_err(|_| unavailable())?;
    if !desktop_floor_namespace(metadata.is_dir(), metadata.file_type().is_symlink()) {
        return Err(unavailable());
    }
    // Keep activation outside the floor directory so losing that directory
    // cannot restore legacy admission. Both are part of the reader floor.
    let marker = root.with_extension("activated");
    match std::fs::symlink_metadata(&marker) {
        Ok(_) if desktop_floor_marker_matches(&read(&marker)?) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            write_synced_file(&marker, MARKER)?;
            crate::fs_durability::sync_parent(&marker).map_err(|_| unavailable())?;
        }
        _ => return Err(unavailable()),
    }
    let bytes = serde_json::to_vec(record).map_err(|_| unavailable())?;
    let (temporary, mut file) =
        open_pending_floor(root, record.owner.epoch, &record.receiver.boot)?;
    let result = (|| {
        file.write_all(&bytes).map_err(|_| unavailable())?;
        file.sync_all().map_err(|_| unavailable())?;
        // The temporary name need not survive a crash: until replacement the
        // old floor remains authoritative. Sync its complete contents first,
        // then atomically replace and sync the destination's directory entry.
        crate::fs_durability::rename(&temporary, &root.join("floor.json"))
            .map_err(|_| unavailable())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

fn write_synced_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = create_new(path).map_err(|_| unavailable())?;
    file.write_all(bytes).map_err(|_| unavailable())?;
    file.sync_all().map_err(|_| unavailable())
}

fn open_pending_floor(
    root: &Path,
    epoch: u64,
    boot: &str,
) -> Result<(std::path::PathBuf, std::fs::File)> {
    let boot = Sha256::digest(boot.as_bytes());
    // Interrupted writes can retain their filenames. Bound work under the
    // receiver lock and keep names from an earlier boot out of this search.
    for attempt in 0..FLOOR_ATTEMPTS {
        let path = root.join(format!("floor-{epoch}-{boot:x}-{attempt}.tmp"));
        let observation = match create_new(&path) {
            Ok(file) => FloorCreateObservation::Created(file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                FloorCreateObservation::Occupied
            }
            Err(_) => FloorCreateObservation::Unavailable,
        };
        match desktop_floor_create(observation) {
            FloorCreateStep::Use(file) => return Ok((path, file)),
            FloorCreateStep::Retry => {}
            FloorCreateStep::Refuse => return Err(unavailable()),
        }
    }
    Err(unavailable())
}

fn create_new(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    options.open(path)
}

#[cfg(test)]
#[test]
fn interrupted_floor_attempt_cannot_supply_bytes_for_an_epoch_retry() {
    let directory = std::env::temp_dir().join(format!("desktop-floor-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let (interrupted, mut partial) = open_pending_floor(&directory, 7, "first-boot").unwrap();
    partial.write_all(b"interrupted").unwrap();
    let (retry, mut file) = open_pending_floor(&directory, 7, "first-boot").unwrap();
    file.write_all(b"replacement").unwrap();
    assert!(retry
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .ends_with("-1.tmp"));
    assert_eq!(std::fs::read(interrupted).unwrap(), b"interrupted");
    assert_eq!(std::fs::read(retry).unwrap(), b"replacement");
    for _ in 2..FLOOR_ATTEMPTS {
        assert!(open_pending_floor(&directory, 7, "first-boot").is_ok());
    }
    assert!(open_pending_floor(&directory, 7, "first-boot").is_err());
    let (successor, _) = open_pending_floor(&directory, 7, "next-boot").unwrap();
    assert!(successor
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .ends_with("-0.tmp"));
    std::fs::remove_dir_all(directory).unwrap();
}

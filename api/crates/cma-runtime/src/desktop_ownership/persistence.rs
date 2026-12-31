use super::*;
use cma_runtime::desktop_confirmation_effects::{
    confirmation_floor_effects, confirmation_floor_paths, confirmation_marker_effects,
    FloorMarkerEffect, FloorSaveEffect,
};
use cma_runtime::desktop_custody::{
    desktop_floor_format, desktop_floor_marker_matches, desktop_floor_namespace,
    desktop_floor_owner, desktop_floor_size, DESKTOP_FLOOR_ATTEMPTS as FLOOR_ATTEMPTS,
    DESKTOP_FLOOR_READ_BYTES,
};
use cma_runtime::desktop_floor_observation::{
    absent_floor_legacy, desktop_floor_file, desktop_pending_floor, floor_load_step,
    floor_marker_step, floor_publish_outcome, DesktopPendingFloor, FloorLoadStep, FloorMarkerStep,
    FloorMetadata, FloorPublication,
};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;

// formal: no decision — Project the platform metadata result and preserve its error kind.
fn observe_metadata(path: &Path) -> FloorMetadata {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => FloorMetadata::Found {
            directory: metadata.is_dir(),
            symlink: metadata.file_type().is_symlink(),
        },
        Err(error) => FloorMetadata::Error(error.kind() as u32),
    }
}

// formal: core — Apply the observed namespace, marker and decoded floor policy in order. | desktop_floor_observation::floor_load_step
pub(super) fn load(root: &Path) -> Result<Option<Record>> {
    let (activation, floor) = confirmation_floor_paths();
    let marker = root.with_extension(activation);
    let not_found = std::io::ErrorKind::NotFound as u32;
    match floor_load_step(observe_metadata(root), not_found) {
        FloorLoadStep::CheckLegacyMarker => {
            return if absent_floor_legacy(observe_metadata(&marker), not_found) {
                Ok(None)
            } else {
                Err(unavailable())
            };
        }
        FloorLoadStep::ReadMarker => {}
        FloorLoadStep::Refuse => return Err(unavailable()),
    }
    // Even an empty namespace is an interrupted activation, never legacy.
    if !desktop_floor_marker_matches(&read(&marker)?) {
        return Err(unavailable());
    }
    let record: Record =
        serde_json::from_slice(&read(&root.join(floor))?).map_err(|_| unavailable())?;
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

// formal: core — Check the open descriptor and the retained floor length. | desktop_floor_observation::desktop_floor_file
fn read(path: &Path) -> Result<Vec<u8>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    let file = options.open(path).map_err(|_| unavailable())?;
    let regular = file.metadata().map_err(|_| unavailable())?.is_file();
    let file = desktop_floor_file(file, regular).ok_or_else(unavailable)?;
    let mut bytes = Vec::new();
    file.take(DESKTOP_FLOOR_READ_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| unavailable())?;
    if !desktop_floor_size(bytes.len() as u64) {
        return Err(unavailable());
    }
    Ok(bytes)
}

// formal: core — Apply the checked activation marker, write, sync, rename and failed-write cleanup plans. | desktop_confirmation_effects::confirmation_floor_effects
pub(super) fn save(root: &Path, record: &Record) -> Result<()> {
    crate::fs_durability::create_dir_all(root).map_err(|_| unavailable())?;
    let metadata = std::fs::symlink_metadata(root).map_err(|_| unavailable())?;
    if !desktop_floor_namespace(metadata.is_dir(), metadata.file_type().is_symlink()) {
        return Err(unavailable());
    }
    // Keep activation outside the floor directory so losing that directory
    // cannot restore legacy admission. Both are part of the reader floor.
    let (activation, floor) = confirmation_floor_paths();
    let marker = root.with_extension(activation);
    match floor_marker_step(
        observe_metadata(&marker),
        std::io::ErrorKind::NotFound as u32,
    ) {
        FloorMarkerStep::Read => {
            if !desktop_floor_marker_matches(&read(&marker)?) {
                return Err(unavailable());
            }
        }
        FloorMarkerStep::WriteAndSyncParent => {
            for effect in confirmation_marker_effects(&marker) {
                match effect {
                    FloorMarkerEffect::Write { path, bytes } => write_synced_file(path, bytes)?,
                    FloorMarkerEffect::SyncParent(path) => {
                        crate::fs_durability::sync_parent(path).map_err(|_| unavailable())?;
                    }
                }
            }
        }
        FloorMarkerStep::Refuse => return Err(unavailable()),
    }
    let bytes = serde_json::to_vec(record).map_err(|_| unavailable())?;
    let (temporary, mut file) =
        open_pending_floor(root, record.owner.epoch, &record.receiver.boot)?;
    let result = (|| {
        for effect in confirmation_floor_effects(&bytes, &temporary, &root.join(floor)) {
            match effect {
                FloorSaveEffect::Write(data) => file.write_all(data).map_err(|_| unavailable())?,
                FloorSaveEffect::SyncFile => file.sync_all().map_err(|_| unavailable())?,
                // Sync the complete temporary contents before replacing and syncing the floor.
                FloorSaveEffect::Rename { from, to } => {
                    crate::fs_durability::rename(from, to).map_err(|_| unavailable())?;
                }
            }
        }
        Ok(())
    })();
    match floor_publish_outcome(result, temporary) {
        FloorPublication::Keep => Ok(()),
        FloorPublication::RemovePending(path, error) => {
            let _ = std::fs::remove_file(path);
            Err(error)
        }
    }
}

// formal: no decision — Create, write and sync the supplied file in order.
fn write_synced_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = create_new(path).map_err(|_| unavailable())?;
    file.write_all(bytes).map_err(|_| unavailable())?;
    file.sync_all().map_err(|_| unavailable())
}

// formal: core — Try the original bounded suffixes and carry the selected name and descriptor. | desktop_floor_observation::desktop_pending_floor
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
        let created = create_new(&path).map_err(|error| error.kind() as u32);
        match desktop_pending_floor(created, path, std::io::ErrorKind::AlreadyExists as u32) {
            DesktopPendingFloor::Use(path, file) => return Ok((path, file)),
            DesktopPendingFloor::Retry => {}
            DesktopPendingFloor::Refuse => return Err(unavailable()),
        }
    }
    Err(unavailable())
}

// formal: no decision — Pass the native exclusive-create options to the filesystem.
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

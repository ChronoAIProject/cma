//! Removal writer ownership lives outside archived home bytes. A stable lock
//! serializes boot claim/publication with the final authority check and scrub.
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use cma_runtime::discard::{writer_claim, writer_file, writer_guard, RemovalWriter, WriterFile};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Writer {
    sandbox_id: String,
    home_identity: String,
    generation: u64,
    boot_id: String,
}

impl Writer {
    fn evidence(&self) -> RemovalWriter<'_> {
        RemovalWriter {
            sandbox: self.sandbox_id.as_bytes(),
            home: self.home_identity.as_bytes(),
            generation: self.generation,
            boot: self.boot_id.as_bytes(),
        }
    }
}

fn identity(config: &RuntimeConfig, boot_id: &str) -> Result<Writer> {
    Ok(Writer {
        sandbox_id: config.sandbox_id.clone(),
        home_identity: config.home_identity.clone().ok_or_else(invalid)?,
        generation: config.generation,
        boot_id: boot_id.into(),
    })
}

// formal: blocked — Observe native file metadata and acquire std::fs file locks with O_NOFOLLOW. | writer_file_contract
fn lock(config: &RuntimeConfig, create: bool, shared: bool) -> Result<File> {
    if create {
        crate::fs_durability::create_dir_all(&config.state_root).map_err(io_error)?;
    }
    if !crate::paths::path_is_directory(&config.state_root) {
        return Err(invalid());
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(config.state_root.join("workspace-removal-writer-v1.lock"))
        .map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    if !writer_file(WriterFile::Lock, metadata.is_file(), metadata.len()) {
        return Err(invalid());
    }
    let locked = if shared {
        file.try_lock_shared()
    } else {
        file.try_lock()
    };
    locked.map_err(|_| {
        RuntimeError::unavailable(
            "workspace_removal_writer_busy",
            "Workspace removal writer is held by another operation",
        )
    })?;
    Ok(file)
}

fn record_path(config: &RuntimeConfig) -> std::path::PathBuf {
    config.state_root.join("workspace-removal-writer-v1.json")
}

// formal: blocked — Open the no-follow record, read metadata and decode its Serde fields. | writer_file_contract
fn read(config: &RuntimeConfig) -> Result<Option<Writer>> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(record_path(config))
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
    };
    let metadata = file.metadata().map_err(io_error)?;
    if !writer_file(WriterFile::Record, metadata.is_file(), metadata.len()) {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(io_error)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| invalid())
}

/// Called only by supervisor construction, with a freshly generated boot ID.
/// Keep the returned lock through home generation initialization. Probes and
/// replay can only verify this record, so stale processes cannot reclaim it.
// formal: blocked — Hold the startup lock while projecting the persisted Serde writer and configured home. | writer_claim_contract
pub(crate) fn claim(config: &RuntimeConfig, boot_id: &str) -> Result<Option<File>> {
    if config.home_identity.is_none() {
        return Ok(None);
    }
    let guard = lock(config, true, false)?;
    let next = identity(config, boot_id)?;
    let saved = read(config)?;
    if !writer_claim(saved.as_ref().map(Writer::evidence), next.evidence()) {
        return Err(invalid());
    }
    Ok(Some(guard))
}

/// The caller still holds claim's lock, and has initialized the home binding.
pub(crate) fn publish_claim(config: &RuntimeConfig, boot_id: &str) -> Result<()> {
    if config.home_identity.is_none() {
        return Ok(());
    }
    crate::persistent_home::verify(config)?.ok_or_else(invalid)?;
    let next = identity(config, boot_id)?;
    let bytes = serde_json::to_vec(&next).map_err(|_| invalid())?;
    let digest = Sha256::digest(&bytes);
    let (temporary, mut file) = (0..256)
        .find_map(|index| {
            let path = config
                .state_root
                .join(format!(".workspace-removal-writer-{digest:x}-{index}.tmp"));
            match OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            {
                Ok(file) => Some(Ok((path, file))),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(error) => Some(Err(io_error(error))),
            }
        })
        .ok_or_else(invalid)??;
    let result = (|| {
        file.write_all(&bytes).map_err(io_error)?;
        file.sync_all().map_err(io_error)?;
        crate::fs_durability::rename(&temporary, &record_path(config)).map_err(io_error)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result?;
    Ok(())
}

pub(crate) fn guard(config: &RuntimeConfig, boot_id: &str) -> Result<File> {
    guard_with_mode(config, boot_id, false)
}

pub(crate) fn guard_shared(config: &RuntimeConfig, boot_id: &str) -> Result<File> {
    guard_with_mode(config, boot_id, true)
}

// formal: blocked — Project the locked Serde record before the filesystem verification of persistent home. | writer_guard_contract
fn guard_with_mode(config: &RuntimeConfig, boot_id: &str, shared: bool) -> Result<File> {
    let file = lock(config, false, shared)?;
    let saved = read(config)?;
    let current = identity(config, boot_id)?;
    if !writer_guard(saved.as_ref().map(Writer::evidence), current.evidence()) {
        return Err(invalid());
    }
    if crate::persistent_home::verify(config)?.is_none() {
        return Err(invalid());
    }
    Ok(file)
}

fn invalid() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_removal_writer_stale",
        "this supervisor boot does not own current Workspace removal authority",
    )
}
fn io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_removal_writer_unavailable", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_boot_may_claim_but_cannot_guard_until_published() {
        let root = std::env::temp_dir().join(format!("cma-writer-{}", uuid::Uuid::new_v4()));
        let mut config = RuntimeConfig::for_test(root.join("home"));
        config.home_identity = Some("owner".into());
        config.generation = 9;
        let old = identity(&config, "old").unwrap();
        let save = |writer: &Writer| {
            std::fs::write(record_path(&config), serde_json::to_vec(writer).unwrap()).unwrap();
        };
        std::fs::create_dir_all(&config.state_root).unwrap();
        save(&old);
        drop(claim(&config, "new").unwrap());
        assert_eq!(
            guard(&config, "new").unwrap_err().code,
            "workspace_removal_writer_stale"
        );
        assert_eq!(
            guard_shared(&config, "new").unwrap_err().code,
            "workspace_removal_writer_stale"
        );
        let mut wrong = identity(&config, "new").unwrap();
        wrong.generation += 1;
        save(&wrong);
        assert!(claim(&config, "new").is_err());
        wrong.generation -= 1;
        wrong.home_identity = "other".into();
        save(&wrong);
        assert!(claim(&config, "new").is_err());
        wrong.home_identity = old.home_identity;
        wrong.sandbox_id.push('x');
        save(&wrong);
        assert!(claim(&config, "new").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}

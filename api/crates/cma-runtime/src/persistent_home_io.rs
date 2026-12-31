use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use cma_runtime::persistent_home_rules::{
    home_binding_publish, home_binding_read_limit, home_binding_retry, home_binding_size,
    home_binding_suffix, home_directory, home_initial_entry, home_initial_writer,
    home_inventory_index_fits, home_link_action, home_read_step, home_record_metadata,
    home_temporary_name, HomeBindingPublish, HomeDirectoryAction, HomeDirectoryObservation,
    HomeInitialEntry, HomeLinkAction, HomeLinkResult, HomeReadStep, HomeTemporary,
};
use sha2::{Digest, Sha256};

use super::{invalid, Binding};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};

const DIRECTORY: &str = "home-binding";
const CANONICAL: &str = "binding.json";

// formal: no decision — Join the standard home binding directory to the configured state root.
fn directory(config: &RuntimeConfig) -> PathBuf {
    config.state_root.join(DIRECTORY)
}

// formal: core — Accept the observed real directory, preserve absence and reject every other type. | persistent_home_rules::home_directory
fn check_directory(path: &Path) -> Result<bool> {
    let observed = match std::fs::symlink_metadata(path) {
        Ok(metadata) => HomeDirectoryObservation::Found {
            directory: metadata.is_dir(),
            symlink: metadata.file_type().is_symlink(),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            HomeDirectoryObservation::Missing
        }
        Err(error) => HomeDirectoryObservation::Failed(error),
    };
    match home_directory(observed) {
        HomeDirectoryAction::Read => Ok(true),
        HomeDirectoryAction::Absent => Ok(false),
        HomeDirectoryAction::Invalid => {
            Err(invalid("home binding directory is not a real directory"))
        }
        HomeDirectoryAction::Failed(error) => Err(unavailable(error)),
    }
}

// formal: core — Select the original ordered directory observations before reading the canonical record. | persistent_home_rules::home_read_step
pub(super) fn read(config: &RuntimeConfig) -> Result<Option<Binding>> {
    let step = home_read_step(true, check_directory(&config.state_root)?);
    let HomeReadStep::InspectDirectory = step else {
        return Ok(None);
    };
    let step = home_read_step(false, check_directory(&directory(config))?);
    let HomeReadStep::ReadBinding = step else {
        return Ok(None);
    };
    read_file(&directory(config).join(CANONICAL))
}

// formal: no decision — Read and decode the optional record through the original bounded file reader.
fn read_file(path: &Path) -> Result<Option<Binding>> {
    open_record(path)?
        .map(|file| {
            let bytes = read_bytes(&file)?;
            serde_json::from_slice(&bytes).map_err(|_| invalid("home binding is malformed"))
        })
        .transpose()
}

// formal: no decision — Open the existing file with native flags and project the foreign NotFound/error result.
fn open_record(path: &Path) -> Result<Option<File>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    match options.open(path) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(unavailable(error)),
    }
}

// formal: core — Require the file and the bytes read to fit the original home binding limit. | persistent_home_rules::home_binding_size
fn read_bytes(file: &File) -> Result<Vec<u8>> {
    let metadata = file.metadata().map_err(unavailable)?;
    if !home_record_metadata(metadata.is_file(), false, metadata.len()) {
        return Err(invalid("home binding is not a bounded regular file"));
    }
    let mut bytes = Vec::new();
    file.take(home_binding_read_limit())
        .read_to_end(&mut bytes)
        .map_err(unavailable)?;
    if !home_binding_size(bytes.len() as u64) {
        return Err(invalid("home binding exceeds its size bound"));
    }
    Ok(bytes)
}

// formal: core — Check the original initial inventory names before evaluating the observed lock or temporary files. | persistent_home_rules::home_initial_entry
pub(super) fn uninitialized(config: &RuntimeConfig) -> Result<bool> {
    if !check_directory(&config.state_root)? {
        return Ok(true);
    }
    for entry in std::fs::read_dir(&config.state_root).map_err(unavailable)? {
        let entry = entry.map_err(unavailable)?;
        // A fresh supervisor acquires this empty lock before home creation;
        // its ownership record is published only after the home binding. A
        // missing binding alongside any actual writer record still refuses.
        match home_initial_entry(entry.file_name().as_encoded_bytes()) {
            HomeInitialEntry::Writer => {
                let metadata = std::fs::symlink_metadata(entry.path()).map_err(unavailable)?;
                if !home_initial_writer(
                    metadata.is_file(),
                    metadata.file_type().is_symlink(),
                    metadata.len(),
                ) {
                    return Err(invalid("home initialization writer lock is unsafe"));
                }
            }
            HomeInitialEntry::Directory => {}
            HomeInitialEntry::Occupied => return Ok(false),
        }
    }
    if check_directory(&directory(config))? {
        // Temporary writes are never authority, including a partial write at
        // process loss. Only a published binding can precede installation.
        temporary_files(config)?;
    }
    Ok(true)
}

// formal: core — Choose link or replacement and recheck any existing initial binding before removing the stage. | persistent_home_rules::home_binding_publish
pub(super) fn publish(config: &RuntimeConfig, record: &Binding, initial: bool) -> Result<()> {
    record.validate(config)?;
    let root = directory(config);
    check_directory(&config.state_root)?;
    check_directory(&root)?;
    crate::fs_durability::create_dir_all(&root).map_err(unavailable)?;
    let bytes =
        serde_json::to_vec(record).map_err(|_| invalid("home binding cannot be serialized"))?;
    let temporary = staged_path(&root, &bytes);
    stage_exact(&temporary, &bytes)?;
    let canonical = root.join(CANONICAL);
    match home_binding_publish(initial, temporary, canonical) {
        HomeBindingPublish::Link(temporary, canonical) => {
            // An existing record is authoritative until its decoded content matches the request.
            let observed = match crate::fs_durability::hard_link(&temporary, &canonical) {
                Ok(()) => HomeLinkResult::Published,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    HomeLinkResult::Exists(error)
                }
                Err(error) => HomeLinkResult::Failed(error),
            };
            match home_link_action(observed) {
                HomeLinkAction::RemoveStage => {}
                HomeLinkAction::InspectBinding(error) => {
                    let existing = read(config)?;
                    if !home_binding_retry(
                        existing.as_ref().map(Binding::retry_record),
                        record.retry_record(),
                    ) {
                        return Err(unavailable(error));
                    }
                }
                HomeLinkAction::Refuse(error) => return Err(unavailable(error)),
            }
            crate::fs_durability::remove_file(&temporary).map_err(unavailable)
        }
        HomeBindingPublish::Replace(temporary, canonical) => {
            crate::fs_durability::rename(&temporary, &canonical).map_err(unavailable)
        }
    }
}

// formal: no decision — Format the digest of the intended binding bytes into the existing temporary path.
fn staged_path(root: &Path, bytes: &[u8]) -> PathBuf {
    // Native assignment publishes its lineage before lifecycle ingress can
    // accept an operation. Its exact binding bytes are stable across retries.
    root.join(format!(".home-{:x}.tmp", Sha256::digest(bytes)))
}

// formal: core — Write only the missing suffix after checking the exact staged prefix. | persistent_home_rules::home_binding_suffix
fn stage_exact(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path).map_err(unavailable)?;
    file.lock().map_err(unavailable)?;
    let staged = read_bytes(&file)?;
    let offset = home_binding_suffix(bytes, &staged)
        .ok_or_else(|| invalid("staged home binding does not match its intended bytes"))?;
    // The filename pins the complete bytes. A matching prefix is an
    // interrupted write and can be completed before publishing authority.
    file.seek(SeekFrom::End(0)).map_err(unavailable)?;
    file.write_all(&bytes[offset..])
        .and_then(|_| file.sync_all())
        .map_err(unavailable)
}

// formal: core — Preserve first refusal and return only the recognized bounded staged files. | persistent_home_rules::home_temporary_name
fn temporary_files(config: &RuntimeConfig) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for (count, entry) in std::fs::read_dir(directory(config))
        .map_err(unavailable)?
        .enumerate()
    {
        if !home_inventory_index_fits(count) {
            return Err(invalid("home binding directory has too many entries"));
        }
        let entry = entry.map_err(unavailable)?;
        let name = entry.file_name();
        match home_temporary_name(name.to_str().map(str::as_bytes)) {
            HomeTemporary::Canonical => continue,
            HomeTemporary::Staged => {}
            HomeTemporary::InvalidEncoding => {
                return Err(invalid("home binding filename is invalid"));
            }
            HomeTemporary::Unknown => {
                return Err(invalid("home binding directory has an unknown entry"));
            }
        }
        let metadata = std::fs::symlink_metadata(entry.path()).map_err(unavailable)?;
        if !home_record_metadata(
            metadata.is_file(),
            metadata.file_type().is_symlink(),
            metadata.len(),
        ) {
            return Err(invalid(
                "unpublished home binding is not a bounded regular file",
            ));
        }
        paths.push(entry.path());
    }
    Ok(paths)
}

// formal: no decision — Remove each file selected by the checked staged inventory.
pub(super) fn clean_temporary(config: &RuntimeConfig) -> Result<()> {
    for path in temporary_files(config)? {
        crate::fs_durability::remove_file(&path).map_err(unavailable)?;
    }
    Ok(())
}

// formal: no decision — Map the original I/O error to the home binding response.
fn unavailable(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "persistent_home_unavailable",
        format!("home binding I/O: {error}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_binding_publication_only_reuses_exact_staged_bytes() {
        let root = std::env::temp_dir().join(format!("home-binding-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let mut config = RuntimeConfig::for_test(root.join("home"));
        config.home_identity = Some("a".repeat(43));
        std::fs::create_dir_all(directory(&config)).unwrap();
        let binding = Binding::new(&config).unwrap();
        let bytes = serde_json::to_vec(&binding).unwrap();
        let temporary = staged_path(&directory(&config), &bytes);
        std::fs::write(&temporary, b"{truncated").unwrap();
        let error = publish(&config, &binding, true).unwrap_err();
        assert_eq!(error.code, "persistent_home_invalid");
        assert!(read(&config).unwrap().is_none());
        assert_eq!(std::fs::read(&temporary).unwrap(), b"{truncated");

        std::fs::write(&temporary, &bytes[..bytes.len() / 2]).unwrap();
        publish(&config, &binding, true).unwrap();
        assert_eq!(read(&config).unwrap(), Some(binding.clone()));
        assert!(!temporary.exists());

        config.generation += 1;
        let mut successor = binding;
        successor.runtime_generation = config.generation;
        let bytes = serde_json::to_vec(&successor).unwrap();
        let temporary = staged_path(&directory(&config), &bytes);
        std::fs::write(&temporary, &bytes[..bytes.len() / 2]).unwrap();
        assert_eq!(super::super::initialize(&config).unwrap(), Some(successor));
        assert!(!temporary.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}

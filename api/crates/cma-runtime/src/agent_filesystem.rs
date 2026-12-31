//! Descriptor-relative filesystem operations confined to the retained `/home`.
//! No filesystem path from the caller is ever passed to an absolute-path open.
use crate::{
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
};
use base64::Engine as _;
use cma_runtime::enforcement::{self, FileScope, ProviderExclusion};
use cma_runtime::filesystem_rules::{
    agent_file_cleanup_error, agent_file_entry_kind, agent_file_entry_size, agent_file_error,
    agent_file_hidden, agent_file_identity, agent_file_publication, agent_file_read_bound, agent_file_staging,
    agent_file_version, agent_file_write_intent, covers_private_runtime_paths,
    descriptor_effect_succeeded, descriptor_file_version_matches, descriptor_home,
    descriptor_identity_matches, descriptor_mkdir_existing,
    descriptor_removal_start, descriptor_rename_source, plan_descriptor_removal,
    AgentFileEntryKind, AgentFileError, AgentFileErrorKind, AgentFilePublication, AgentFileVersion,
    AgentFileWriteIntent, DescriptorHome, RemovalKind,
};
use cma_runtime_wire::agent_filesystem::{
    AgentFileDeleteReceipt, AgentFileDeleteRequest, AgentFileEntry, AgentFileKind,
    AgentFileListReceipt, AgentFileListRequest, AgentFileReadReceipt, AgentFileReadRequest,
    AgentFileWriteReceipt, AgentFileWriteRequest, MAX_AGENT_FILE_BYTES, MAX_AGENT_FILE_ENTRIES,
};
use sha2::{Digest as _, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::Write as _,
    os::{fd::AsRawFd as _, unix::fs::OpenOptionsExt as _},
    path::Path,
};

mod existing_file;
mod rename;
pub(crate) use rename::rename as rename_file;
pub(crate) mod io;
use io::{cstring, descend, mkdir, names, open_at, parent, read_regular, rename, stat, unlink};

/// Read the opt-in before the runtime admits filesystem writes.
// formal: core — Forward the original optional environment value to the checked file mode rule. | enforcement::preserve_mode
pub(crate) fn preserve_mode_enabled(
    env: &std::collections::BTreeMap<String, String>,
) -> std::result::Result<bool, String> {
    const FLAG: &str = "CHRONO_RUNTIME_PRESERVE_FILE_MODE_ENABLED";
    enforcement::preserve_mode(env.get(FLAG).map(|value| value.as_bytes()))
        .map_err(|()| format!("{FLAG} must be 0, 1, false or true"))
}

#[allow(clippy::useless_conversion)] // libc mode widths depend on the platform.
// formal: core — Apply the checked native kind, visibility and size to each authorized entry. | filesystem_rules::agent_file_entry_kind
pub(crate) fn list(
    config: &RuntimeConfig,
    request: AgentFileListRequest,
) -> Result<AgentFileListReceipt> {
    identity(
        config,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    check_scope(
        config,
        request.owner_access,
        &request.protected_paths,
        &request.path,
        false,
    )?;
    let root = root(config)?;
    let directory = descend(&root, &request.path, false)?;
    let mut entries = Vec::new();
    for name in names(&directory)? {
        let path = if request.path.is_empty() {
            name.clone()
        } else {
            format!("{}/{}", request.path, name)
        };
        if check_scope(
            config,
            request.owner_access,
            &request.protected_paths,
            &path,
            false,
        )
        .is_err()
        {
            continue;
        }
        let metadata = stat(&directory, &name)?;
        let kind = match agent_file_entry_kind(
            metadata.st_mode.into(), libc::S_IFMT.into(), libc::S_IFDIR.into(),
            libc::S_IFREG.into(), libc::S_IFLNK.into(),
        ) {
            AgentFileEntryKind::Directory => AgentFileKind::Directory,
            AgentFileEntryKind::Regular => AgentFileKind::File,
            AgentFileEntryKind::Symlink => AgentFileKind::Symlink,
            AgentFileEntryKind::Other => continue,
        };
        entries.push(AgentFileEntry {
            path,
            hidden: agent_file_hidden(name.as_bytes()),
            name,
            kind,
            size_bytes: agent_file_entry_size(metadata.st_size),
            // Directory listings never hash file bodies; opening a file returns
            // its version. Large home trees remain cheap to browse.
            sha256: None,
        });
    }
    entries.sort_by(|a, b| {
        let directory_rank = |kind: AgentFileKind| {
            if kind == AgentFileKind::Directory {
                0
            } else {
                1
            }
        };
        (directory_rank(a.kind), a.name.to_lowercase())
            .cmp(&(directory_rank(b.kind), b.name.to_lowercase()))
    });
    Ok(AgentFileListReceipt {
        path: request.path,
        entries,
    })
}

// formal: core — Check the original read bound after identity and before opening the authorized descriptor. | filesystem_rules::agent_file_read_bound
pub(crate) fn read(
    config: &RuntimeConfig,
    request: AgentFileReadRequest,
) -> Result<AgentFileReadReceipt> {
    identity(
        config,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    if !agent_file_read_bound(request.max_bytes, MAX_AGENT_FILE_BYTES) {
        return Err(rejected("file read bound is invalid"));
    }
    check_scope(
        config,
        request.owner_access,
        &request.protected_paths,
        &request.path,
        false,
    )?;
    let root = root(config)?;
    let (parent, name) = parent(&root, &request.path, false)?;
    let bytes = read_regular(&parent, &name, request.max_bytes)?;
    Ok(AgentFileReadReceipt {
        path: request.path,
        size_bytes: bytes.len() as u64,
        sha256: digest(&bytes),
        content_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

// formal: core — Forward the original request and mode setter to the checked write path. | filesystem_rules::agent_file_version
pub(crate) fn write(
    config: &RuntimeConfig,
    request: AgentFileWriteRequest,
) -> Result<AgentFileWriteReceipt> {
    write_with_mode_change(config, request, existing_file::set_mode)
}

// formal: core — Forward the original request and mode callback into the checked write path. | filesystem_rules::agent_file_version
fn write_with_mode_change(
    config: &RuntimeConfig,
    request: AgentFileWriteRequest,
    set_mode: impl FnOnce(&File, libc::mode_t) -> Result<()>,
) -> Result<AgentFileWriteReceipt> {
    write_with_hooks(
        config,
        request,
        set_mode,
        #[cfg(test)]
        |_, _| {},
    )
}

#[allow(clippy::useless_conversion, clippy::unnecessary_cast)] // libc metadata widths depend on the platform.
// formal: core — Validate the observed target and carry the selected publication through its original effect sequence. | filesystem_rules::agent_file_version
fn write_with_hooks(
    config: &RuntimeConfig,
    request: AgentFileWriteRequest,
    set_mode: impl FnOnce(&File, libc::mode_t) -> Result<()>,
    #[cfg(test)] before_create_publish: impl FnOnce(&File, &str),
) -> Result<AgentFileWriteReceipt> {
    identity(
        config,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    let bytes = request
        .content()
        .map_err(|_| rejected("file content is invalid or too large"))?;
    check_scope(
        config,
        request.owner_access,
        &request.protected_paths,
        &request.path,
        false,
    )?;
    let root = root(config)?;
    let (parent, name) = parent(&root, &request.path, true)?;
    let expected = request.expected_sha256.as_deref().map(str::as_bytes);
    match agent_file_write_intent(request.directory, bytes.len(), expected) {
        AgentFileWriteIntent::RefuseDirectoryContent => {
            return Err(rejected("directory creation cannot include file content"));
        }
        AgentFileWriteIntent::Directory => {
            mkdir(&parent, &name)?;
            let _directory = open_at(&parent, &name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
            return Ok(AgentFileWriteReceipt {
                path: request.path,
                size_bytes: 0,
                sha256: digest(&[]),
            });
        }
        AgentFileWriteIntent::File => {}
    }
    let content_sha256 = digest(&bytes);
    let mut verified = None;
    let observed = match stat(&parent, &name) {
        Ok(metadata) => {
            if !descriptor_rename_source(
                metadata.st_mode.into(), metadata.st_nlink.into(),
                libc::S_IFMT.into(), libc::S_IFREG.into(),
            ) {
                return Err(rejected("target is not an single-link regular file"));
            }
            // Updating an existing file requires its version. This also prevents
            // a delayed create/upload from replacing somebody else's new file.
            let current = if config.preserve_file_mode {
                let original = existing_file::Original::open(&parent, &name, &metadata)?;
                let current = original.digest().to_owned();
                verified = Some(original);
                current
            } else {
                digest(&read_regular(&parent, &name, MAX_AGENT_FILE_BYTES)?)
            };
            Some((metadata, current))
        }
        Err(error) if descriptor_file_version_matches(error.code.as_bytes(), b"file_not_found") => None,
        Err(error) => return Err(error),
    };
    let previous = match agent_file_version(
        observed.as_ref().map(|(_, current)| current.as_bytes()),
        content_sha256.as_bytes(),
        expected,
    ) {
        AgentFileVersion::Replay => {
            return Ok(AgentFileWriteReceipt {
                path: request.path,
                size_bytes: bytes.len() as u64,
                sha256: content_sha256,
            });
        }
        AgentFileVersion::Write => observed.map(|(metadata, _)| {
            (metadata.st_mode.into(), (metadata.st_dev as u64, metadata.st_ino as u64))
        }),
        AgentFileVersion::Occupied => return Err(name_taken()),
        AgentFileVersion::Changed => return Err(conflict()),
    };
    let publication = agent_file_publication(verified, previous);
    let stage_identity = (
        &request.boot_id,
        &request.path,
        &request.expected_sha256,
        &content_sha256,
    );
    let stage_identity = serde_json::to_vec(&stage_identity)
        .map_err(|error| io_error(std::io::Error::other(error)))?;
    let stage_prefix = format!(".cma-write-{}", digest(&stage_identity));
    if let AgentFilePublication::Verified(original) = &publication {
        original.require_staging_policy(&parent)?;
    }
    let (access, mode) = agent_file_staging(&publication, libc::O_RDWR, libc::O_WRONLY, 0o600);
    // Rust std maps raw Unix EEXIST to AlreadyExists (Rust 1.96.1, library/std/src/sys/io/error/unix.rs).
    let flags = access | libc::O_CREAT | libc::O_EXCL | libc::O_NONBLOCK;
    let (stage_name, mut stage) = crate::agent_attachment::staging_names(stage_prefix)
        .find_map(|name| {
            match crate::agent_attachment::open_at(
                &parent,
                &name,
                flags,
                mode as libc::mode_t,
            ) {
                Ok(file) => Some(Ok((name, file))),
                Err(error) if descriptor_mkdir_existing(error.raw_os_error(), libc::EEXIST) => None,
                Err(error) => Some(Err(io_error(error))),
            }
        })
        .ok_or_else(crate::agent_attachment::staging_exhausted)??;
    let result = (|| {
        stage.write_all(&bytes).map_err(io_error)?;
        if let AgentFilePublication::Verified(original) = &publication {
            existing_file::check_parent_binding(&root, &request.path, &parent)?;
            original.restore_mode(&parent, &name, &stage_name, &stage, set_mode)?;
        }
        stage.sync_all().map_err(io_error)?;
        if let AgentFilePublication::Verified(original) = &publication {
            existing_file::check_parent_binding(&root, &request.path, &parent)?;
            original.publish(&parent, &name, &stage_name, &stage, &content_sha256)?;
        } else if let AgentFilePublication::Replace(_, (device, inode)) = publication {
            let current = stat(&parent, &name)?;
            if !descriptor_identity_matches(device, inode, current.st_dev as u64, current.st_ino as u64)
                || !descriptor_file_version_matches(
                    digest(&read_regular(&parent, &name, MAX_AGENT_FILE_BYTES)?).as_bytes(),
                    expected.expect("existing version"),
                )
            {
                return Err(conflict());
            }
            rename(&parent, &stage_name, &name)?;
        } else {
            // linkat publishes exclusively, so a concurrent create never gets overwritten.
            let source = cstring(&stage_name)?;
            let destination = cstring(&name)?;
            #[cfg(test)]
            before_create_publish(&parent, &stage_name);
            // SAFETY: both names are single components and the directory FD stays live.
            let status = unsafe {
                libc::linkat(
                    parent.as_raw_fd(),
                    source.as_ptr(),
                    parent.as_raw_fd(),
                    destination.as_ptr(),
                    0,
                )
            };
            if !descriptor_effect_succeeded(status.into()) {
                let error = std::io::Error::last_os_error();
                return Err(if descriptor_mkdir_existing(error.raw_os_error(), libc::EEXIST) {
                    name_taken()
                } else {
                    io_error(error)
                });
            }
            unlink(&parent, &stage_name, false)?;
        }
        parent.sync_all().map_err(io_error)?;
        Ok(AgentFileWriteReceipt {
            path: request.path,
            size_bytes: bytes.len() as u64,
            sha256: content_sha256,
        })
    })();
    if result.is_err() {
        match existing_file::cleanup_stage(&parent, &stage_name, &stage) {
            Err(error) if agent_file_cleanup_error(error.code.as_bytes()) => {
                tracing::warn!(code = %error.code, "could not clean up file staging");
            }
            _ => {}
        }
    }
    result
}

// formal: core — Validate the request before applying the original removal mode and budget to the observed parent. | filesystem_rules::descriptor_removal_start
pub(crate) fn delete(
    config: &RuntimeConfig,
    request: AgentFileDeleteRequest,
) -> Result<AgentFileDeleteReceipt> {
    identity(
        config,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    let mut start = descriptor_removal_start(request.recursive, MAX_AGENT_FILE_ENTRIES);
    check_scope(
        config,
        request.owner_access,
        &request.protected_paths,
        &request.path,
        start.removing,
    )?;
    let root = root(config)?;
    let (parent, name) = parent(&root, &request.path, false)?;
    remove(
        &parent,
        &name,
        start.recursive,
        &mut start.remaining,
        start.depth,
        &mut names,
    )?;
    parent.sync_all().map_err(io_error)?;
    Ok(AgentFileDeleteReceipt {
        path: request.path,
        deleted: true,
    })
}

// formal: core — Apply the verified scope to the observed native paths and provider exclusions. | enforcement::file_scope
pub(crate) fn check_scope(
    config: &RuntimeConfig,
    owner: bool,
    provider_paths: &[String],
    path: &str,
    remove: bool,
) -> Result<()> {
    let runtime_private = covers_runtime_state(config, path, remove);
    let exclusions = if runtime_private || owner {
        Vec::new()
    } else {
        provider_exclusions(provider_paths)
    };
    match enforcement::file_scope(runtime_private, owner, &exclusions, path.as_bytes(), remove) {
        FileScope::Allow => Ok(()),
        FileScope::PrivateState => Err(rejected(
            "runtime state and checkpoint files are not public files",
        )),
        FileScope::Unshared => Err(rejected(
            "runtime credentials and control files are not shared",
        )),
    }
}

// formal: core — Apply the retained Home requirement and verified non-owner scope to the incoming path. | enforcement::may_use_shared_file_read
pub(crate) fn may_read_under_shared_gate(
    config: &RuntimeConfig,
    provider_paths: &[String],
    path: &str,
) -> bool {
    let retained = config.home_identity.is_some();
    if !retained {
        return false;
    }
    enforcement::may_use_shared_file_read(
        retained,
        covers_runtime_state(config, path, false),
        &provider_exclusions(provider_paths),
        path.as_bytes(),
    )
}

// formal: core — Project the actual Home, state, checkpoint and request components into the checked scope rule. | filesystem_rules::covers_private_runtime_paths
fn covers_runtime_state(config: &RuntimeConfig, path: &str, remove: bool) -> bool {
    use crate::paths::path_parts;

    covers_private_runtime_paths(
        &path_parts(&config.home),
        &path_parts(&config.state_root),
        &path_parts(&config.checkpoint_root),
        &path_parts(Path::new(path)),
        remove,
    )
}

// formal: blocked — Read wire path validity based on std::path::Components before the checked scope rule. | file_scope_contract
fn provider_exclusions(paths: &[String]) -> Vec<ProviderExclusion<'_>> {
    paths
        .iter()
        .map(|path| ProviderExclusion {
            path: path.as_bytes(),
            valid: cma_runtime_wire::agent_filesystem::valid_path(path),
        })
        .collect()
}

// formal: blocked — libc supplies metadata and descriptor operations selected by filesystem_rules::plan_descriptor_removal, descriptor_identity_matches and enforcement::removal_budget. | filesystem_rules::descriptor_removal_distinguishes_files_recursion_and_depth
#[allow(clippy::unnecessary_cast)] // libc mode, device and inode widths depend on the platform.
fn remove(
    parent: &File,
    name: &str,
    recursive: bool,
    remaining: &mut usize,
    depth: usize,
    read_names: &mut impl FnMut(&File) -> Result<Vec<String>>,
) -> Result<()> {
    *remaining = enforcement::removal_budget(*remaining, depth)
        .ok_or_else(|| rejected("directory deletion exceeds its entry or depth limit"))?;
    let metadata = stat(parent, name)?;
    let child_depth = match plan_descriptor_removal(
        metadata.st_mode as u32, libc::S_IFMT as u32, libc::S_IFDIR as u32, recursive, depth,
    ) {
        RemovalKind::Leaf => return unlink(parent, name, false),
        RemovalKind::Directory => None,
        RemovalKind::Descend(child_depth) => Some(child_depth),
        RemovalKind::Exhausted => return Err(rejected("directory deletion exceeds its entry or depth limit")),
    };
    let directory = open_at(parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
    if let Some(child_depth) = child_depth {
        let children = read_names(&directory)?;
        for child in children {
            remove(&directory, &child, true, remaining, child_depth, read_names)?;
        }
    }
    let current = stat(parent, name)?;
    if !descriptor_identity_matches(
        metadata.st_dev as u64, metadata.st_ino as u64, current.st_dev as u64, current.st_ino as u64,
    ) {
        return Err(conflict());
    }
    unlink(parent, name, true)
}

// formal: core — Select the exact native Home components before opening the authorized descriptor. | filesystem_rules::descriptor_home
fn root(config: &RuntimeConfig) -> Result<File> {
    let path = match descriptor_home(&crate::paths::path_parts(&config.home), cfg!(test)) {
        DescriptorHome::Persistent => {
            if !crate::agent_attachment::supported(config) {
                return Err(rejected("filesystem requires the complete persistent home"));
            }
            Path::new("/home")
        }
        DescriptorHome::Fixture => config.home.as_path(),
        DescriptorHome::Refused => {
            return Err(rejected("filesystem requires the complete persistent home"));
        }
    };
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(io_error)
}
// formal: core — Match the configured identity against the actual request after Wire validation. | filesystem_rules::agent_file_identity
fn identity(config: &RuntimeConfig, sandbox: &str, generation: u64, boot: &str) -> Result<()> {
    let requested = cma_runtime_wire::agent_filesystem::valid_identity(sandbox, generation, boot)
        .then_some((sandbox.as_bytes(), generation));
    if !agent_file_identity(requested, config.sandbox_id.as_bytes(), config.generation) {
        return Err(rejected("filesystem request does not name this runtime"));
    }
    Ok(())
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
// formal: core — Project the native error and apply the checked refusal precedence. | filesystem_rules::agent_file_error
fn io_error(error: std::io::Error) -> RuntimeError {
    let kind = match error.kind() {
        std::io::ErrorKind::NotFound => AgentFileErrorKind::Missing,
        std::io::ErrorKind::PermissionDenied => AgentFileErrorKind::Denied,
        _ => AgentFileErrorKind::Other,
    };
    match agent_file_error(kind, error.raw_os_error(), libc::ELOOP, libc::ENOTDIR) {
        AgentFileError::Missing => {
            RuntimeError::rejected("file_not_found", "file or directory does not exist")
        }
        AgentFileError::Denied => {
            RuntimeError::rejected("filesystem_permission", "file permission denied")
        }
        AgentFileError::Traversal => rejected("symlinks and non-directory parents are not traversable"),
        AgentFileError::Unavailable => RuntimeError::unavailable("filesystem_io", "filesystem operation failed"),
    }
}
fn rejected(detail: &str) -> RuntimeError {
    RuntimeError::rejected("filesystem_rejected", detail)
}
fn name_taken() -> RuntimeError {
    RuntimeError::rejected("file_name_taken", "destination already exists")
}
fn conflict() -> RuntimeError {
    RuntimeError::rejected("file_conflict", "file changed since it was read")
}

#[cfg(test)]
#[path = "agent_filesystem_tests.rs"]
mod tests;

//! Add one skill without rewriting the home or replacing any existing entry.
use crate::{
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
    paths::{path_is_directory, safe_component},
};
use layer3_adapter::{AgentSkillInstallReceipt, AgentSkillInstallRequest};
use std::{
    io::Write as _,
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
};

#[cfg(test)]
#[path = "agent_skill_install_tests.rs"]
pub(crate) mod tests;

pub(crate) use crate::agent_skill_upgrade::preparation::Stage;

pub(crate) const MARKER: &str = ".cma-install-receipt.json";

pub(crate) fn validate(request: &AgentSkillInstallRequest) -> Result<()> {
    safe_component(request.agent_id.as_str(), "agent id")?;
    safe_component(&request.skill.id, "skill id")?;
    if matches!(request.skill.id.as_str(), "nyxid" | "ornn-agent-manual-cli")
        || !request.has_valid_sha256()
        || request.operation_id != request.expected_operation_id()
        || request
            .skill
            .version
            .as_ref()
            .is_some_and(|version| version.is_empty() || version.len() > 256)
        || request.skill.archive_sha256.len() != 64
        || !request
            .skill
            .archive_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(rejected("invalid immutable skill installation request"));
    }
    if let Some(upgrade) = &request.upgrade {
        if upgrade.sequence == 0
            || upgrade.previous.id != request.skill.id
            || upgrade.previous.version == request.skill.version
            || upgrade
                .previous
                .version
                .as_ref()
                .is_some_and(|v| v.is_empty() || v.len() > 256)
            || upgrade.previous.archive_sha256.len() != 64
            || !upgrade
                .previous
                .archive_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || upgrade.previous_receipt.as_ref().is_some_and(|receipt| {
                receipt.agent_id != request.agent_id
                    || receipt.skill_id != request.skill.id
                    || receipt.archive_sha256 != upgrade.previous.archive_sha256
                    || receipt.request_sha256.len() != 64
            })
        {
            return Err(crate::agent_skill_upgrade::conflict(
                "invalid previous installation identity",
            ));
        }
    }
    Ok(())
}

pub(crate) fn root(config: &RuntimeConfig, request: &AgentSkillInstallRequest) -> Result<PathBuf> {
    crate::persistent_home::verify(config)?;
    let root = config.agent_home(request.agent_id.as_str()).join("skills");
    let relative = root
        .strip_prefix(&config.home)
        .map_err(|_| rejected("skill path escaped runtime home"))?;
    let mut cursor = config.home.clone();
    if !path_is_directory(&cursor) {
        return Err(rejected("runtime home is not a real directory"));
    }
    for part in relative.components() {
        cursor.push(part);
        if !path_is_directory(&cursor) {
            return Err(rejected("skill parent is not a real directory"));
        }
    }
    Ok(root)
}

#[cfg(test)]
fn preflight(config: &RuntimeConfig, request: &AgentSkillInstallRequest) -> Result<()> {
    validate(request)?;
    let path = root(config, request)?.join(&request.skill.id);
    if request.upgrade.is_some() {
        return crate::agent_skill_upgrade::preflight(config, request);
    }
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
        Ok(_) => Err(rejected("skill destination already exists")),
    }
}

pub(crate) fn recover(
    config: &RuntimeConfig,
    request: &AgentSkillInstallRequest,
) -> Result<Option<AgentSkillInstallReceipt>> {
    validate(request)?;
    let path = root(config, request)?.join(&request.skill.id);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
        Ok(metadata) if metadata.is_dir() && !metadata.is_symlink() => {}
        Ok(_) => return Err(rejected("skill destination is not a real directory")),
    }
    let marker = path.join(MARKER);
    let metadata = std::fs::symlink_metadata(&marker)
        .map_err(|_| rejected("existing skill has no matching install receipt"))?;
    if !metadata.is_file() || metadata.is_symlink() || metadata.len() > 4096 {
        return Err(rejected("invalid skill install receipt"));
    }
    let receipt: AgentSkillInstallReceipt =
        serde_json::from_slice(&std::fs::read(marker).map_err(io_error)?)
            .map_err(|_| rejected("invalid skill install receipt"))?;
    if !receipt.matches(request) {
        return Err(rejected("existing skill belongs to another installation"));
    }
    Ok(Some(receipt))
}

#[cfg(test)]
pub(crate) async fn install(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    request: &AgentSkillInstallRequest,
) -> Result<AgentSkillInstallReceipt> {
    install_guarded(config, client, request, &|| Ok(())).await
}

pub(crate) async fn install_guarded(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    request: &AgentSkillInstallRequest,
    check: &(impl Fn() -> Result<()> + Sync),
) -> Result<AgentSkillInstallReceipt> {
    check()?;
    validate(request)?;
    if request.upgrade.is_some() {
        return crate::agent_skill_upgrade::install_guarded(config, client, request, check).await;
    }
    let parent = root(config, request)?;
    let prefix = format!(".cma-skill-{}", request.request_sha256);
    let evidence = Stage::evidence(config, request);
    if let Some(receipt) = recover(config, request)? {
        if let Ok(Some(stage)) = Stage::read(config, &evidence, &parent, &prefix) {
            let _ = stage.clean(&evidence);
        }
        return Ok(receipt);
    }
    if let Some(stage) = Stage::read(config, &evidence, &parent, &prefix)? {
        stage.clean(&evidence)?;
    }
    let target = parent.join(&request.skill.id);
    let reservation = Stage::reserve(config, &evidence, &parent, &prefix)?;
    let result = prepare_and_publish(config, client, request, check, &reservation, &target).await;
    if let Err(error) = reservation.clean(&evidence) {
        tracing::warn!(code = %error.code, "skill stage cleanup refused");
    }
    result
}

async fn prepare_and_publish(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    request: &AgentSkillInstallRequest,
    check: &(impl Fn() -> Result<()> + Sync),
    reservation: &Stage,
    target: &Path,
) -> Result<AgentSkillInstallReceipt> {
    let candidate = crate::agent_skill_upgrade::install_staged_archive(
        config,
        client,
        &request.skill,
        reservation,
        "candidate",
        check,
    )
    .await?;
    // The archive cannot supply or overwrite our publication proof.
    let receipt = AgentSkillInstallReceipt::from_request(request);
    write_receipt(&candidate, &receipt)?;
    root(config, request)?;
    check()?;
    reservation.require_current()?;
    reservation.publish("candidate", &candidate, target)?;
    Ok(receipt)
}

pub(crate) fn write_receipt(
    directory: &std::fs::File,
    receipt: &AgentSkillInstallReceipt,
) -> Result<()> {
    let mut marker = crate::agent_attachment::open_at(
        directory,
        MARKER,
        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
        0o600,
    )
    .map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            rejected("archive contains a reserved installation receipt")
        } else {
            io_error(error)
        }
    })?;
    marker
        .write_all(&serde_json::to_vec(receipt).expect("serializable receipt"))
        .map_err(io_error)?;
    marker.sync_all().map_err(io_error)?;
    directory.sync_all().map_err(io_error)
}

// Publish atomically and refuse even an empty existing directory. A check followed
// by ordinary rename would silently overwrite a concurrent owner-created entry.
pub(crate) fn rename_new(source: &Path, destination: &Path) -> std::io::Result<()> {
    rename_new_at(libc::AT_FDCWD, source, libc::AT_FDCWD, destination)
}

pub(crate) fn rename_new_at(
    source_fd: i32,
    source: &Path,
    destination_fd: i32,
    destination: &Path,
) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    #[cfg(target_os = "linux")]
    let result = unsafe {
        // musl does not export renameat2 on every supported version. Invoke the
        // same atomic no-replace syscall using libc's architecture-specific ID.
        libc::syscall(
            libc::SYS_renameat2,
            source_fd,
            source.as_ptr(),
            destination_fd,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            source_fd,
            source.as_ptr(),
            destination_fd,
            destination.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let result = -1;
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
pub(super) fn rejected(detail: &str) -> RuntimeError {
    RuntimeError::rejected("agent_skill_install_conflict", detail)
}

/// Publish a complete record in the private runtime state directory. A crash
/// can leave a pending file, which the same operation rewrites on retry.
pub(crate) fn publish_record(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| rejected("invalid skill evidence name"))?;
    let pending = path.with_file_name(format!(".{name}.pending"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&pending)
        .map_err(io_error)?;
    let metadata = file.metadata().map_err(io_error)?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(rejected(
            "skill evidence pending entry is not a private regular file",
        ));
    }
    file.set_len(0).map_err(io_error)?;
    file.write_all(bytes).map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    rename_new(&pending, path).map_err(io_error)?;
    crate::fs_durability::sync_parent(path).map_err(io_error)
}

pub(crate) fn io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "agent_skill_install_unavailable",
        format!("skill filesystem operation: {error}"),
    )
}

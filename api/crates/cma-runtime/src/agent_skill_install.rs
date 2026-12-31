//! Add one skill without rewriting the home or replacing any existing entry.
use crate::{
    agent_skill_upgrade::tree,
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
    paths::path_is_directory,
};
use cma_runtime::skill_destination::{
    commit_status, marker_conflict, pending_record, pending_upgrade, resume_publication, stage_absent,
    FileFault,
};
use cma_runtime::skill_install_policy::{
    skill_install_refusal, PreviousSkillReceipt, SkillInstallEvidence, SkillInstallRefusal,
    SkillUpgradeEvidence, SkillVersion,
};
use cma_runtime_wire::agent_skill_install::{AgentSkillInstallReceipt, AgentSkillInstallRequest};
use std::{
    fs::File,
    io::Write as _,
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
};

#[cfg(test)]
#[path = "agent_skill_install_tests.rs"]
pub(crate) mod tests;

pub(crate) use crate::agent_skill_upgrade::preparation::Stage;

pub(crate) const MARKER: &str = ".cma-install-receipt.json";

// formal: no decision — Borrow the decoded fields and the separately computed wire digest.
pub(crate) fn skill_evidence<'a>(
    request: &'a AgentSkillInstallRequest,
    computed_digest: &'a str,
) -> SkillInstallEvidence<'a> {
    let current = &request.skill;
    SkillInstallEvidence {
        operation: &request.operation_id,
        digest: request.request_sha256.as_bytes(),
        computed_digest: computed_digest.as_bytes(),
        agent: request.agent_id.as_str(),
        current: SkillVersion {
            id: &current.id,
            version: current.version.as_deref().map(str::as_bytes),
            archive: current.archive_sha256.as_bytes(),
        },
        upgrade: request
            .upgrade
            .as_deref()
            .map(|upgrade| SkillUpgradeEvidence {
                sequence: upgrade.sequence,
                previous: SkillVersion {
                    id: &upgrade.previous.id,
                    version: upgrade.previous.version.as_deref().map(str::as_bytes),
                    archive: upgrade.previous.archive_sha256.as_bytes(),
                },
                previous_receipt: upgrade.previous_receipt.as_ref().map(|receipt| {
                    PreviousSkillReceipt {
                        agent: receipt.agent_id.as_str().as_bytes(),
                        skill: receipt.skill_id.as_bytes(),
                        archive: receipt.archive_sha256.as_bytes(),
                        digest: receipt.request_sha256.as_bytes(),
                    }
                }),
            }),
    }
}

// formal: core — Read the wire digest and preserve the exact Skill policy refusal. | skill_install_policy::skill_install_refusal
pub(crate) fn validate(request: &AgentSkillInstallRequest) -> Result<()> {
    let computed_digest = request.computed_sha256();
    match skill_install_refusal(skill_evidence(request, &computed_digest)) {
        None => Ok(()),
        Some(SkillInstallRefusal::AgentName) => Err(RuntimeError::rejected(
            "invalid_name",
            "agent id must be one safe path component",
        )),
        Some(SkillInstallRefusal::SkillName) => Err(RuntimeError::rejected(
            "invalid_name",
            "skill id must be one safe path component",
        )),
        Some(SkillInstallRefusal::ImmutableRequest) => {
            Err(rejected("invalid immutable skill installation request"))
        }
        Some(SkillInstallRefusal::PreviousInstallation) => Err(
            crate::agent_skill_upgrade::conflict("invalid previous installation identity"),
        ),
    }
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

#[cfg(test)]
fn recover(
    config: &RuntimeConfig,
    request: &AgentSkillInstallRequest,
) -> Result<Option<AgentSkillInstallReceipt>> {
    validate(request)?;
    let path = root(config, request)?;
    let parent = tree::directory(&path)?;
    let Some((receipt, target)) = recover_open(&parent, request)? else {
        return Ok(None);
    };
    verify_replay(
        &config.home,
        &Stage::evidence(config, request),
        &parent,
        &target,
    )?;
    require_live_target(&path, &parent, &request.skill.id, &target)?;
    Ok(Some(receipt))
}

// formal: no decision — Map the two named library observations and preserve the caller’s original I/O error.
pub(super) fn file_fault(error: &std::io::Error) -> FileFault {
    match error.kind() {
        std::io::ErrorKind::NotFound => FileFault::Absent,
        std::io::ErrorKind::AlreadyExists => FileFault::Occupied,
        _ => FileFault::Other,
    }
}

// formal: core — Consult the private preparation record only when there is no publication record. | skill_destination::resume_publication
fn verify_replay(home: &Path, evidence: &Path, parent: &File, target: &File) -> Result<()> {
    let (published, _) = Stage::verify_publication(home, evidence, parent, target)?;
    let prepared = if published {
        None
    } else {
        Some(Stage::has_preparation(evidence)?)
    };
    if !resume_publication(published, prepared) {
        return Err(rejected(
            "prepared skill lacks verified publication evidence",
        ));
    }
    Ok(())
}

// formal: core — Require a real target and the exact stored wire receipt for replay. | skill_destination::stage_absent
fn recover_open(
    parent: &File,
    request: &AgentSkillInstallRequest,
) -> Result<Option<(AgentSkillInstallReceipt, File)>> {
    let target = match crate::agent_attachment::open_at(
        parent,
        &request.skill.id,
        libc::O_RDONLY | libc::O_DIRECTORY,
        0,
    ) {
        Err(error) if stage_absent(file_fault(&error)) => return Ok(None),
        Err(_) => return Err(rejected("skill destination is not a real directory")),
        Ok(directory) => directory,
    };
    let receipt = tree::read_receipt(&target)
        .map_err(|_| rejected("invalid skill install receipt"))?
        .ok_or_else(|| rejected("existing skill has no matching install receipt"))?;
    if !receipt.matches(request) {
        return Err(rejected("existing skill belongs to another installation"));
    }
    Ok(Some((receipt, target)))
}

// formal: core — Reopen both names and check the device and inode of each held descriptor. | skill_custody::held_directory
pub(super) fn require_live_target(
    path: &Path,
    parent: &File,
    name: &str,
    target: &File,
) -> Result<()> {
    tree::require_directory(&tree::directory(path)?, parent)?;
    tree::require_child(parent, name, target)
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
    if pending_upgrade(request.upgrade.as_ref().map(|upgrade| upgrade.sequence)) {
        return crate::agent_skill_upgrade::install_guarded(config, client, request, check).await;
    }
    let parent = root(config, request)?;
    let installed = tree::directory(&parent)?;
    let prefix = format!(".cma-skill-{}", request.request_sha256);
    let evidence = Stage::evidence(config, request);
    if let Some((receipt, target)) = recover_open(&installed, request)? {
        verify_replay(&config.home, &evidence, &installed, &target)?;
        if let Some(stage) = Stage::read(config, &evidence, &parent, &prefix)? {
            if let Err(error) = stage.clean(&evidence) {
                tracing::warn!(code = %error.code, "published skill staging cleanup pending");
            }
        }
        check()?;
        require_live_target(&parent, &installed, &request.skill.id, &target)?;
        Stage::finish_search(&evidence)?;
        return Ok(receipt);
    }
    if let Some(stage) = Stage::read(config, &evidence, &parent, &prefix)? {
        stage.clean(&evidence)?;
    }
    let target = parent.join(&request.skill.id);
    let reservation = Stage::reserve(config, &evidence, &parent, &prefix)?;
    reservation.require_parent(&installed)?;
    let result = prepare_and_publish(config, client, request, check, &reservation, &target).await;
    if let Err(error) = reservation.clean(&evidence) {
        tracing::warn!(code = %error.code, "skill stage cleanup refused");
    }
    let (receipt, candidate) = result?;
    Stage::finish_search(&evidence)?;
    if !tree::matches_receipt(tree::read_receipt(&candidate)?.as_ref(), &receipt) {
        return Err(rejected("skill publication receipt changed"));
    }
    require_live_target(&parent, &installed, &request.skill.id, &candidate)?;
    Ok(receipt)
}

// formal: core — Finish extraction and descriptor checks before recording and publishing the stage. | skill_destination::stage_sibling
async fn prepare_and_publish(
    config: &RuntimeConfig,
    client: &reqwest::Client,
    request: &AgentSkillInstallRequest,
    check: &(impl Fn() -> Result<()> + Sync),
    reservation: &Stage,
    target: &Path,
) -> Result<(AgentSkillInstallReceipt, File)> {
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
    Ok((receipt, candidate))
}

// formal: core — Create the marker exclusively and preserve non-collision I/O errors. | skill_destination::marker_conflict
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
        if marker_conflict(file_fault(&error)) {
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
// formal: core — Apply descriptor-relative no-replace publication from the working directory. | skill_destination::commit_status
pub(crate) fn rename_new(source: &Path, destination: &Path) -> std::io::Result<()> {
    rename_new_at(libc::AT_FDCWD, source, libc::AT_FDCWD, destination)
}

// formal: core — Keep platform-specific no-replace flags and translate the raw syscall status. | skill_destination::commit_status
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
    if commit_status(result as i64) {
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
// formal: core — Write the checked pending file using exclusive publication. | skill_destination::pending_record
pub(crate) fn publish_record(path: &Path, bytes: &[u8]) -> Result<()> {
    write_record(path, bytes, rename_new)
}

// formal: core — Replace the prior evidence only after writing and syncing the checked file. | skill_destination::pending_record
pub(super) fn replace_record(path: &Path, bytes: &[u8]) -> Result<()> {
    write_record(path, bytes, |pending, path| std::fs::rename(pending, path))
}

// formal: core — Verify regular type and link count before truncating the pending file. | skill_destination::pending_record
fn write_record(
    path: &Path,
    bytes: &[u8],
    commit: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<()> {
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
    if !pending_record(metadata.is_file(), metadata.nlink()) {
        return Err(rejected(
            "skill evidence pending entry is not a private regular file",
        ));
    }
    file.set_len(0).map_err(io_error)?;
    file.write_all(bytes).map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    commit(&pending, path).map_err(io_error)?;
    crate::fs_durability::sync_parent(path).map_err(io_error)
}

pub(crate) fn io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "agent_skill_install_unavailable",
        format!("skill filesystem operation: {error}"),
    )
}

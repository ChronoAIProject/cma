//! Add one skill without rewriting the home or replacing any existing entry.
use crate::{
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
    paths::{path_is_directory, safe_component},
};
use layer3_adapter::{AgentSkillInstallReceipt, AgentSkillInstallRequest};
use std::{
    io::{Read as _, Write as _},
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
};

#[cfg(test)]
#[path = "agent_skill_install_tests.rs"]
mod tests;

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
        if let Ok(Some(stage)) = Stage::read(&evidence, &parent, &prefix) {
            let _ = stage.clean(&evidence);
        }
        return Ok(receipt);
    }
    if let Some(stage) = Stage::read(&evidence, &parent, &prefix)? {
        stage.clean(&evidence)?;
    }
    let target = parent.join(&request.skill.id);
    let reservation = Stage::reserve(&evidence, &parent, &prefix)?;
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
    let staging = reservation.path.join("candidate");
    crate::skills::install_prepared(config, client, &request.skill, &staging).await?;
    check()?;
    reservation.require_current()?;
    // The archive cannot supply or overwrite our publication proof.
    let receipt = AgentSkillInstallReceipt::from_request(request);
    let mut marker = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(staging.join(MARKER))
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                rejected("archive contains a reserved installation receipt")
            } else {
                io_error(error)
            }
        })?;
    marker
        .write_all(&serde_json::to_vec(&receipt).expect("serializable receipt"))
        .map_err(io_error)?;
    marker.sync_all().map_err(io_error)?;
    crate::fs_durability::sync_tree(&staging).map_err(io_error)?;
    root(config, request)?;
    check()?;
    reservation.require_current()?;
    rename_new(&staging, target).map_err(io_error)?;
    crate::fs_durability::sync_parent(target).map_err(io_error)?;
    Ok(receipt)
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct StageIdentity {
    attempt: usize,
    device: u64,
    inode: u64,
}

pub(crate) struct Stage {
    pub(crate) path: PathBuf,
    identity: StageIdentity,
}

impl Stage {
    const ATTEMPTS: usize = 32;

    pub(crate) fn evidence(config: &RuntimeConfig, request: &AgentSkillInstallRequest) -> PathBuf {
        config
            .state_root
            .join(format!("skill-stage-{}.json", request.request_sha256))
    }

    pub(crate) fn read(evidence: &Path, parent: &Path, prefix: &str) -> Result<Option<Self>> {
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(evidence)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error(error)),
        };
        let metadata = file.metadata().map_err(io_error)?;
        if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > 1024 {
            return Err(rejected("invalid skill stage reservation"));
        }
        let identity: StageIdentity = serde_json::from_reader(file.take(1024))
            .map_err(|_| rejected("invalid skill stage reservation"))?;
        if identity.attempt >= Self::ATTEMPTS {
            return Err(rejected("invalid skill stage attempt"));
        }
        let name = crate::agent_attachment::staging_names(prefix.to_owned())
            .nth(identity.attempt)
            .expect("bounded attempt");
        Ok(Some(Self {
            path: parent.join(name),
            identity,
        }))
    }

    pub(crate) fn reserve(evidence: &Path, parent: &Path, prefix: &str) -> Result<Self> {
        for (attempt, name) in crate::agent_attachment::staging_names(prefix.to_owned())
            .take(Self::ATTEMPTS)
            .enumerate()
        {
            let path = parent.join(name);
            match crate::fs_durability::create_dir(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(io_error(error)),
            }
            let metadata = std::fs::symlink_metadata(&path).map_err(io_error)?;
            if !metadata.is_dir() {
                return Err(rejected("skill stage changed during reservation"));
            }
            let identity = StageIdentity {
                attempt,
                device: metadata.dev(),
                inode: metadata.ino(),
            };
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(evidence)
                .map_err(io_error)?;
            serde_json::to_writer(&mut file, &identity)
                .map_err(std::io::Error::other)
                .map_err(io_error)?;
            file.sync_all().map_err(io_error)?;
            crate::fs_durability::sync_parent(evidence).map_err(io_error)?;
            return Ok(Self { path, identity });
        }
        Err(rejected("no vacant skill stage"))
    }

    fn current(&self, metadata: &std::fs::Metadata) -> bool {
        metadata.is_dir()
            && metadata.dev() == self.identity.device
            && metadata.ino() == self.identity.inode
    }

    pub(crate) fn require_current(&self) -> Result<()> {
        if std::fs::symlink_metadata(&self.path).is_ok_and(|metadata| self.current(&metadata)) {
            Ok(())
        } else {
            Err(rejected("skill stage no longer belongs to the operation"))
        }
    }

    pub(crate) fn clean(&self, evidence: &Path) -> Result<()> {
        match std::fs::symlink_metadata(&self.path) {
            Ok(metadata) if self.current(&metadata) => {
                crate::fs_durability::remove_dir_all(&self.path).map_err(io_error)?;
            }
            Ok(_) => return Err(rejected("skill stage no longer belongs to the operation")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(error)),
        }
        crate::fs_durability::remove_file(evidence).map_err(io_error)
    }
}

// Publish atomically and refuse even an empty existing directory. A check followed
// by ordinary rename would silently overwrite a concurrent owner-created entry.
pub(crate) fn rename_new(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    #[cfg(target_os = "linux")]
    let result = unsafe {
        // musl does not export renameat2 on every supported version. Invoke the
        // same atomic no-replace syscall using libc's architecture-specific ID.
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let result =
        unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let result = -1;
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
fn rejected(detail: &str) -> RuntimeError {
    RuntimeError::rejected("agent_skill_install_conflict", detail)
}
pub(crate) fn io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "agent_skill_install_unavailable",
        format!("skill filesystem operation: {error}"),
    )
}

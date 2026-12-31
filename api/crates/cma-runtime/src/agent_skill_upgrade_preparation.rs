//! Durable bounded preparation; terminal exhaustion prevents restart-side publication.
use super::{conflict, tree, tree::open_entry};
use crate::{
    agent_attachment::{staging_name, STAGING_PROBES},
    agent_filesystem::io as fd,
    agent_skill_install::{
        file_fault, io_error, publish_record, rejected, rename_new_at, replace_record,
    },
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
};
use cma_runtime::skill_preparation::{
    allocation_matches, attempt_available, attempt_complete, attempt_readable, interrupted_write,
    search_fits,
};
use cma_runtime::skill_custody::{
    missing_entry, recorded_inode, same_device, stage_record, volume_directory,
};
use cma_runtime::skill_destination::{
    probe_allowed, stage_absent, stage_collision, stage_root_ready, stage_sibling,
};
use cma_runtime::skill_exchange::{
    attempt_gap, first_free_attempt, isolation_candidate, private_allocation,
};
use cma_runtime::skill_recovery::allocation_retry;
use cma_runtime_wire::agent_skill_install::{
    AgentSkillInstallRequest, MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS as LIMIT,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self as std_io, Read as _},
    os::{
        fd::AsRawFd as _,
        unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    },
    path::{Path, PathBuf},
};

#[path = "agent_skill_upgrade_custody.rs"]
mod custody;
#[path = "agent_skill_upgrade_publication.rs"]
mod publication;

pub(super) fn refusal() -> RuntimeError {
    let reason =
        cma_runtime_wire::agent_skill_install::AgentSkillUpgradeRefusal::PreparationExhausted;
    RuntimeError::rejected(reason.code(), reason.to_string())
}

// formal: core — Stat attempts in order and read only contiguous records, retaining a single partial suffix. | skill_preparation::attempt_readable
pub(super) fn used(
    evidence: &Path,
    request: &AgentSkillInstallRequest,
) -> Result<(u32, Option<std::path::PathBuf>)> {
    let parent = evidence.parent().expect("evidence parent");
    if std::fs::symlink_metadata(parent).is_err_and(|error| stage_absent(file_fault(&error))) {
        return Ok((0, None));
    }
    let directory = tree::directory(parent)?;
    let mut count = 0;
    let mut missing = false;
    let mut interrupted = None;
    for index in 1..=LIMIT {
        let path = evidence.with_extension(format!("attempt-{index}"));
        let name = path.file_name().unwrap().to_str().unwrap();
        match fd::stat(&directory, name) {
            Err(error) if missing_entry(&error.code) => missing = true,
            Err(error) => return Err(error),
            Ok(_) => {
                let closed = attempt_gap(missing, interrupted.as_ref().map(|_| ()));
                if !attempt_readable(closed, index, LIMIT) || !first_free_attempt(count, index) {
                    return Err(conflict("invalid skill preparation attempt evidence"));
                }
                let bytes = fd::read_regular(&directory, name, 64)?;
                let expected = request.request_sha256.as_bytes();
                if attempt_complete(&bytes, expected) {
                    count += 1;
                } else if interrupted_write(&bytes, expected) {
                    // The former writer opened this record before writing it.
                    // A trailing incomplete record never authorized extraction.
                    interrupted = Some(path);
                } else {
                    return Err(conflict("invalid skill preparation attempt evidence"));
                }
            }
        }
    }
    Ok((count, interrupted))
}

// formal: core — Check the counted prefix before replacing a partial attempt with the next receipt. | skill_preparation::attempt_available
pub(super) fn begin(evidence: &Path, request: &AgentSkillInstallRequest) -> Result<()> {
    let (count, interrupted) = used(evidence, request)?;
    if !attempt_available(count, LIMIT) {
        return Err(refusal());
    }
    let path = evidence.with_extension(format!("attempt-{}", count + 1));
    if let Some(interrupted) = interrupted {
        crate::fs_durability::remove_file(&interrupted).map_err(super::io)?;
    }
    publish_record(&path, request.request_sha256.as_bytes())
}

// formal: core — Return the closed prefix and wire limit to the replacement retry decision. | skill_preparation::attempt_readable
pub(super) fn attempt_budget(evidence: &Path, request: &AgentSkillInstallRequest) -> Result<(u32, u32)> {
    Ok((used(evidence, request)?.0, LIMIT))
}

/// Prepare the directory in the runtime's own namespace on the Home volume.
/// The Agent-facing stage is published only after its inode has been recorded.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StageIdentity {
    attempt: usize,
    device: u64,
    inode: u64,
}

pub(crate) struct Stage {
    pub(crate) path: PathBuf,
    evidence: PathBuf,
    home: PathBuf,
    identity: StageIdentity,
    pending: PathBuf,
    parent: File,
    private: File,
}

impl StageIdentity {
    // formal: core — Record only an inode on the validated Home volume. | skill_custody::volume_directory
    fn from_directory(home: &Path, directory: &File, attempt: usize) -> Result<Self> {
        let DirectoryIdentity(device, inode) = DirectoryIdentity::on_volume(home, directory)?;
        Ok(Self {
            attempt,
            device,
            inode,
        })
    }

    // formal: core — Forward the recorded inode to the checked on-volume comparison. | skill_custody::recorded_inode
    fn matches(self, home: &Path, directory: &File) -> Result<bool> {
        DirectoryIdentity(self.device, self.inode).matches(home, directory)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct DirectoryIdentity(pub(super) u64, pub(super) u64);

impl DirectoryIdentity {
    // formal: core — Read the held entry and root metadata, then check their kind and volume. | skill_custody::volume_directory
    pub(super) fn on_volume(root: &Path, directory: &File) -> Result<Self> {
        let metadata = directory.metadata().map_err(io_error)?;
        let volume = fs::symlink_metadata(root).map_err(io_error)?;
        if !volume_directory(
            volume.is_dir(),
            metadata.is_dir(),
            volume.dev(),
            metadata.dev(),
        ) {
            return Err(stage_changed());
        }
        Ok(Self(metadata.dev(), metadata.ino()))
    }

    // formal: core — Check the recorded inode on the validated current volume. | skill_custody::recorded_inode
    pub(super) fn matches(self, root: &Path, directory: &File) -> Result<bool> {
        Ok(recorded_inode(self.1, Self::on_volume(root, directory)?.1))
    }

    // formal: no decision — Copy the device and inode of the held file.
    pub(crate) fn from_file(file: &File) -> Result<Self> {
        let metadata = file.metadata().map_err(io_error)?;
        Ok(Self(metadata.dev(), metadata.ino()))
    }
}

impl Stage {
    pub(crate) fn evidence(config: &RuntimeConfig, request: &AgentSkillInstallRequest) -> PathBuf {
        config
            .state_root
            .join(format!("skill-stage-{}.json", request.request_sha256))
    }

    // formal: core — Probe the four records in order and propagate every failure except absence. | skill_destination::stage_absent
    pub(crate) fn has_preparation(evidence: &Path) -> Result<bool> {
        for name in [
            evidence.to_owned(),
            evidence.with_extension("allocate"),
            evidence.with_extension("cursor"),
            evidence.with_extension("started"),
        ] {
            match fs::symlink_metadata(name) {
                Ok(_) => return Ok(true),
                Err(error) if stage_absent(file_fault(&error)) => {}
                Err(error) => return Err(io_error(error)),
            }
        }
        Ok(false)
    }

    // formal: core — Open the staging root after creation or a collision and require a held directory. | skill_destination::stage_root_ready
    fn stage_root(config: &RuntimeConfig, evidence: &Path) -> Result<PathBuf> {
        let managed = config.home.join(".cma");
        directory(&managed)?;
        let root = managed.join("skill-staging");
        let creation = crate::fs_durability::create_dir(&root);
        if !stage_root_ready(creation.as_ref().err().map(file_fault)) {
            creation.map_err(io_error)?;
        }
        directory(&root)?;
        let base = evidence
            .file_stem()
            .ok_or_else(|| rejected("invalid skill evidence name"))?;
        Ok(root.join(base))
    }

    pub(crate) fn read(
        config: &RuntimeConfig,
        evidence: &Path,
        parent: &Path,
        prefix: &str,
    ) -> Result<Option<Self>> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(evidence)
        {
            Ok(file) => file,
            Err(error) if stage_absent(file_fault(&error)) => return Ok(None),
            Err(error) => return Err(io_error(error)),
        };
        let metadata = file.metadata().map_err(io_error)?;
        if !stage_record(metadata.is_file(), metadata.nlink(), metadata.len()) {
            return Err(rejected("invalid skill stage reservation"));
        }
        let mut bytes = Vec::new();
        file.take(1024).read_to_end(&mut bytes).map_err(io_error)?;
        let identity: StageIdentity = match serde_json::from_slice(&bytes) {
            Ok(identity) => identity,
            Err(error) if error.is_eof() => {
                // The previous writer exposed the record before completing it.
                // Extraction could only start after fsync of the entire record.
                // Preserve any directory whose identity was never recorded.
                crate::fs_durability::remove_file(evidence).map_err(io_error)?;
                return Ok(None);
            }
            Err(_) => return Err(rejected("invalid skill stage reservation")),
        };
        let name = staging_name(prefix, identity.attempt);
        let pending = Self::stage_root(config, evidence)?;
        let private = directory(pending.parent().expect("skill staging root"))?;
        validate_allocation(&config.home, evidence, &private)?;
        Ok(Some(Self {
            path: parent.join(name),
            evidence: evidence.to_owned(),
            home: config.home.clone(),
            identity,
            pending,
            parent: directory(parent)?,
            private,
        }))
    }

    // formal: core — Validate allocation custody, probe unused names and clear reservation evidence only after collision. | skill_exchange::private_allocation
    pub(crate) fn reserve(
        config: &RuntimeConfig,
        evidence: &Path,
        parent: &Path,
        prefix: &str,
    ) -> Result<Self> {
        let pending = Self::stage_root(config, evidence)?;
        let started = evidence.with_extension("started");
        match fs::symlink_metadata(&started) {
            Ok(_) => {}
            Err(error) if stage_absent(file_fault(&error)) => {
                publish_record(&started, b"1")?;
            }
            Err(error) => return Err(io_error(error)),
        }
        let allocation = evidence.with_extension("allocate");
        let private = directory(pending.parent().expect("skill staging root"))?;
        let destination = directory(parent)?;
        let source_device = private.metadata().map_err(io_error)?.dev();
        let target_device = destination.metadata().map_err(io_error)?.dev();
        if !same_device(source_device, target_device) {
            return Err(rejected("skill destination is on another filesystem"));
        }
        let pending_name = path_name(&pending)?;
        if !validate_allocation(&config.home, evidence, &private)? {
            let probe = fd::stat(&private, pending_name);
            if !probe_allowed(probe.as_ref().err().map(|error| error.code.as_str())) {
                probe?;
                return Err(rejected("skill allocation name is already occupied"));
            }
            publish_record(&allocation, &allocation_record(&config.home, &private)?)?;
        }
        let pending_cstr = std::ffi::CString::new(pending_name)
            .map_err(std_io::Error::other)
            .map_err(io_error)?;
        // SAFETY: the name is one component below the held private directory.
        if unsafe { libc::mkdirat(private.as_raw_fd(), pending_cstr.as_ptr(), 0o700) } != 0 {
            let error = std_io::Error::last_os_error();
            if !allocation_retry(error.raw_os_error(), libc::EEXIST) {
                return Err(io_error(error));
            }
        }
        private.sync_all().map_err(io_error)?;
        let candidate = fd::open_at(
            &private,
            pending_name,
            libc::O_RDONLY | libc::O_DIRECTORY,
            0,
        )?;
        if !private_allocation(source_device, target_device, fd::names(&candidate)?.len()) {
            return Err(rejected("unpublished skill allocation is not empty"));
        }
        let cursor = evidence.with_extension("cursor");
        let first = read_cursor(&cursor)?;
        if !search_fits(first, STAGING_PROBES) {
            return Err(rejected("skill stage index exhausted"));
        }
        let end = first + STAGING_PROBES;
        for attempt in first..end {
            let name = staging_name(prefix, attempt);
            let probe = fd::stat(&destination, &name);
            if !isolation_candidate(probe.as_ref().err().map(|error| error.code.as_str())) {
                probe?;
                continue;
            }
            let path = parent.join(&name);
            let identity = StageIdentity::from_directory(&config.home, &candidate, attempt)?;
            let bytes = serde_json::to_vec(&identity).expect("serializable stage identity");
            publish_record(evidence, &bytes)?;
            match rename_new_at(
                private.as_raw_fd(),
                Path::new(pending_name),
                destination.as_raw_fd(),
                Path::new(&name),
            ) {
                Ok(()) => {
                    private.sync_all().map_err(io_error)?;
                    destination.sync_all().map_err(io_error)?;
                    let stage = Self {
                        path,
                        evidence: evidence.to_owned(),
                        home: config.home.clone(),
                        identity,
                        pending,
                        parent: destination,
                        private,
                    };
                    stage.require_current()?;
                    return Ok(stage);
                }
                Err(error) if stage_collision(file_fault(&error)) => {
                    crate::fs_durability::remove_file(evidence).map_err(io_error)?;
                }
                Err(error) => return Err(io_error(error)),
            }
        }
        replace_record(&cursor, end.to_string().as_bytes())?;
        Err(RuntimeError::unavailable(
            "agent_skill_install_unavailable",
            "skill stage names are occupied in the current search range",
        ))
    }

    // formal: core — Open the staged directory and reject a missing or substituted entry through the recorded identity check. | skill_custody::recorded_inode
    pub(crate) fn open(&self) -> Result<File> {
        let dir = open_entry(&self.parent, path_name(&self.path)?)?.ok_or_else(stage_changed)?;
        if !self.identity.matches(&self.home, &dir)? {
            return Err(stage_changed());
        }
        Ok(dir)
    }

    // formal: core — Require both the held parent and the recorded stage inode. | skill_custody::recorded_inode
    pub(crate) fn require_current(&self) -> Result<()> {
        let parent = tree::directory(self.path.parent().expect("skill stage parent"))?;
        self.require_parent(&parent)?;
        self.open().map(drop)
    }

    // formal: core — Require the same held parent directory before publication. | skill_custody::held_directory
    pub(crate) fn require_parent(&self, parent: &File) -> Result<()> {
        tree::require_directory(parent, &self.parent).map_err(|_| stage_changed())
    }

    pub(crate) fn extraction_name(&self) -> String {
        self.cleanup_name("extract")
    }

    pub(crate) fn finish_search(evidence: &Path) -> Result<()> {
        remove_record(&evidence.with_extension("cursor"))?;
        remove_record(&evidence.with_extension("started"))
    }

    // formal: core — Require matching parent components before naming, recording and publishing the held child. | skill_destination::stage_sibling
    pub(crate) fn publish(&self, entry: &str, expected: &File, target: &Path) -> Result<()> {
        self.require_current()?;
        let target_parent = target.parent().map(crate::paths::path_parts);
        let stage_parent = self.path.parent().map(crate::paths::path_parts);
        if !stage_sibling(target_parent.as_deref(), stage_parent.as_deref()) {
            return Err(rejected("skill target escaped its stage parent"));
        }
        let directory = self.open()?;
        tree::require_child(&directory, entry, expected)?;
        let target_name = path_name(target)?;
        Self::record_publication(&self.home, &self.evidence, &self.parent, expected, None)?;
        rename_new_at(
            directory.as_raw_fd(),
            Path::new(entry),
            self.parent.as_raw_fd(),
            Path::new(target_name),
        )
        .map_err(io_error)?;
        directory.sync_all().map_err(io_error)?;
        self.parent.sync_all().map_err(io_error)?;
        self.require_current()?;
        tree::require_child(&self.parent, target_name, expected)
    }
}

fn stage_changed() -> RuntimeError {
    RuntimeError::unavailable(
        "agent_skill_install_unavailable",
        "skill stage custody changed",
    )
}

// formal: core — Bind the private journal to a directory on the held home volume. | skill_custody::volume_directory
fn allocation_record(home: &Path, private: &File) -> Result<Vec<u8>> {
    let DirectoryIdentity(device, inode) = DirectoryIdentity::on_volume(home, private)?;
    Ok(format!("{device}:{inode}").into_bytes())
}

// formal: core — Decode the device and format its canonical pair with the observed inode for byte comparison. | skill_preparation::allocation_matches
fn validate_allocation(home: &Path, evidence: &Path, private: &File) -> Result<bool> {
    let parent = directory(evidence.parent().expect("evidence parent"))?;
    let allocation = evidence.with_extension("allocate");
    match fd::read_regular(&parent, path_name(&allocation)?, 64) {
        Ok(bytes) => {
            let inode = DirectoryIdentity::on_volume(home, private)?.1;
            let canonical = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| text.split_once(':'))
                .and_then(|(dev, _)| dev.parse::<u64>().ok())
                .map(|dev| format!("{dev}:{inode}"));
            if allocation_matches(&bytes, canonical.as_deref().map(str::as_bytes)) {
                Ok(true)
            } else {
                Err(rejected("skill allocation belongs to a different staging root"))
            }
        }
        Err(error) if missing_entry(&error.code) => Ok(false),
        Err(error) => Err(error),
    }
}

fn path_name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| rejected("invalid skill stage name"))
}

// formal: core — Treat a missing record as already removed and preserve all other errors. | skill_destination::stage_absent
fn remove_record(path: &Path) -> Result<()> {
    match crate::fs_durability::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if stage_absent(file_fault(&error)) => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}

// formal: core — Use the initial cursor only for missing evidence and reject malformed stored indices. | skill_custody::missing_entry
fn read_cursor(path: &Path) -> Result<usize> {
    let directory = tree::directory(path.parent().expect("evidence parent"))?;
    match fd::read_regular(&directory, path_name(path)?, 32) {
        Ok(bytes) => std::str::from_utf8(&bytes)
            .ok()
            .and_then(|index| index.parse().ok())
            .ok_or_else(|| rejected("invalid skill stage search cursor")),
        Err(error) if missing_entry(&error.code) => Ok(0),
        Err(error) => Err(error),
    }
}

fn directory(path: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(io_error)
}

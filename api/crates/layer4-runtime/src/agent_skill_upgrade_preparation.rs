//! Durable bounded preparation; terminal exhaustion prevents restart-side publication.
use super::{
    conflict, tree,
    tree::{isolate, open_entry, reclaim, remove_tree, unlink},
};
use crate::{
    agent_attachment::{staging_name, STAGING_PROBES},
    agent_filesystem::io as fd,
    agent_skill_install::{io_error, publish_record, rejected, rename_new_at, replace_record},
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
};
use layer3_adapter::{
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

pub(super) fn refusal() -> RuntimeError {
    let reason = layer3_adapter::AgentSkillUpgradeRefusal::PreparationExhausted;
    RuntimeError::rejected(reason.code(), reason.to_string())
}

fn used(
    evidence: &Path,
    request: &AgentSkillInstallRequest,
) -> Result<(u32, Option<std::path::PathBuf>)> {
    let parent = evidence.parent().expect("evidence parent");
    if std::fs::symlink_metadata(parent).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok((0, None));
    }
    let directory = tree::directory(parent)?;
    let mut count = 0;
    let mut absent = false;
    let mut interrupted = None;
    for index in 1..=LIMIT {
        let path = evidence.with_extension(format!("attempt-{index}"));
        let name = path.file_name().unwrap().to_str().unwrap();
        match fd::stat(&directory, name) {
            Err(error) if error.code == "file_not_found" => absent = true,
            Err(error) => return Err(error),
            Ok(_) => {
                if absent {
                    return Err(conflict("invalid skill preparation attempt evidence"));
                }
                let bytes = fd::read_regular(&directory, name, 64)?;
                let expected = request.request_sha256.as_bytes();
                if bytes == expected {
                    count += 1;
                } else if expected.starts_with(&bytes) {
                    // The former writer opened this record before writing it.
                    // A trailing incomplete record never authorized extraction.
                    absent = true;
                    interrupted = Some(path);
                } else {
                    return Err(conflict("invalid skill preparation attempt evidence"));
                }
            }
        }
    }
    Ok((count, interrupted))
}

pub(super) fn begin(evidence: &Path, request: &AgentSkillInstallRequest) -> Result<()> {
    let (count, interrupted) = used(evidence, request)?;
    if count == LIMIT {
        return Err(refusal());
    }
    let path = evidence.with_extension(format!("attempt-{}", count + 1));
    if let Some(interrupted) = interrupted {
        crate::fs_durability::remove_file(&interrupted).map_err(super::io)?;
    }
    publish_record(&path, request.request_sha256.as_bytes())
}

pub(super) fn exhausted(evidence: &Path, request: &AgentSkillInstallRequest) -> Result<bool> {
    Ok(used(evidence, request)?.0 == LIMIT)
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
    identity: StageIdentity,
    pending: PathBuf,
    parent: File,
    private: File,
}

impl StageIdentity {
    fn from_directory(directory: &File, attempt: usize) -> Result<Self> {
        let metadata = directory.metadata().map_err(io_error)?;
        Ok(Self {
            attempt,
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }

    fn matches(self, metadata: &fs::Metadata) -> bool {
        metadata.is_dir() && metadata.dev() == self.device && metadata.ino() == self.inode
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct DirectoryIdentity(u64, u64);

impl DirectoryIdentity {
    pub(crate) fn from_file(file: &File) -> Result<Self> {
        let metadata = file.metadata().map_err(io_error)?;
        Ok(Self(metadata.dev(), metadata.ino()))
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct PublicationIdentity {
    parent: DirectoryIdentity,
    target: DirectoryIdentity,
    #[serde(default)]
    displaced: Option<DirectoryIdentity>,
    #[serde(default)]
    confirmed: bool,
}

impl Stage {
    pub(crate) fn evidence(config: &RuntimeConfig, request: &AgentSkillInstallRequest) -> PathBuf {
        config
            .state_root
            .join(format!("skill-stage-{}.json", request.request_sha256))
    }

    fn stage_root(config: &RuntimeConfig, evidence: &Path) -> Result<PathBuf> {
        let managed = config.home.join(".cma");
        directory(&managed)?;
        let root = managed.join("skill-staging");
        match crate::fs_durability::create_dir(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == std_io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_error(error)),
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
            Err(error) if error.kind() == std_io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error(error)),
        };
        let metadata = file.metadata().map_err(io_error)?;
        if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > 1024 {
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
        validate_allocation(evidence, &private)?;
        Ok(Some(Self {
            path: parent.join(name),
            evidence: evidence.to_owned(),
            identity,
            pending,
            parent: directory(parent)?,
            private,
        }))
    }

    pub(crate) fn reserve(
        config: &RuntimeConfig,
        evidence: &Path,
        parent: &Path,
        prefix: &str,
    ) -> Result<Self> {
        let pending = Self::stage_root(config, evidence)?;
        let allocation = evidence.with_extension("allocate");
        let private = directory(pending.parent().expect("skill staging root"))?;
        let destination = directory(parent)?;
        if private.metadata().map_err(io_error)?.dev()
            != destination.metadata().map_err(io_error)?.dev()
        {
            return Err(rejected("skill destination is on another filesystem"));
        }
        let pending_name = path_name(&pending)?;
        if !validate_allocation(evidence, &private)? {
            match fd::stat(&private, pending_name) {
                Ok(_) => return Err(rejected("skill allocation name is already occupied")),
                Err(error) if error.code == "file_not_found" => {}
                Err(error) => return Err(error),
            }
            publish_record(&allocation, &allocation_record(&private)?)?;
        }
        let pending_cstr = std::ffi::CString::new(pending_name)
            .map_err(std_io::Error::other)
            .map_err(io_error)?;
        // SAFETY: the name is one component below the held private directory.
        if unsafe { libc::mkdirat(private.as_raw_fd(), pending_cstr.as_ptr(), 0o700) } != 0 {
            let error = std_io::Error::last_os_error();
            if error.kind() != std_io::ErrorKind::AlreadyExists {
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
        if !fd::names(&candidate)?.is_empty() {
            return Err(rejected("unpublished skill allocation is not empty"));
        }
        let cursor = evidence.with_extension("cursor");
        let first = read_cursor(&cursor)?;
        let end = first
            .checked_add(STAGING_PROBES)
            .ok_or_else(|| rejected("skill stage index exhausted"))?;
        for attempt in first..end {
            let name = staging_name(prefix, attempt);
            match fd::stat(&destination, &name) {
                Ok(_) => continue,
                Err(error) if error.code == "file_not_found" => {}
                Err(error) => return Err(error),
            }
            let path = parent.join(&name);
            let identity = StageIdentity::from_directory(&candidate, attempt)?;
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
                        identity,
                        pending,
                        parent: destination,
                        private,
                    };
                    stage.require_current()?;
                    return Ok(stage);
                }
                Err(error) if error.kind() == std_io::ErrorKind::AlreadyExists => {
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

    pub(crate) fn open(&self) -> Result<File> {
        let dir = open_entry(&self.parent, path_name(&self.path)?)?.ok_or_else(stage_changed)?;
        if !self.identity.matches(&dir.metadata().map_err(io_error)?) {
            return Err(stage_changed());
        }
        Ok(dir)
    }

    pub(crate) fn require_current(&self) -> Result<()> {
        let parent = tree::directory(self.path.parent().expect("skill stage parent"))?;
        self.require_parent(&parent)?;
        self.open().map(drop)
    }

    pub(crate) fn require_parent(&self, parent: &File) -> Result<()> {
        tree::require_directory(parent, &self.parent).map_err(|_| stage_changed())
    }

    pub(crate) fn extraction_name(&self) -> String {
        self.cleanup_name("extract")
    }

    pub(crate) fn finish_search(evidence: &Path) -> Result<()> {
        remove_record(&evidence.with_extension("cursor"))
    }

    pub(crate) fn record_publication(
        evidence: &Path,
        parent: &File,
        candidate: &File,
        displaced: Option<&File>,
    ) -> Result<()> {
        let record = PublicationIdentity {
            parent: DirectoryIdentity::from_file(parent)?,
            target: DirectoryIdentity::from_file(candidate)?,
            displaced: displaced.map(DirectoryIdentity::from_file).transpose()?,
            confirmed: false,
        };
        Self::write_publication(evidence, &record)
    }

    fn write_publication(evidence: &Path, record: &PublicationIdentity) -> Result<()> {
        replace_record(
            &evidence.with_extension("publication"),
            &serde_json::to_vec(record).expect("serializable publication identity"),
        )
    }

    fn read_publication(
        evidence: &Path,
        parent: &File,
        target: &File,
    ) -> Result<Option<PublicationIdentity>> {
        let record = evidence.with_extension("publication");
        let state = tree::directory(record.parent().expect("evidence parent"))?;
        let bytes = match fd::read_regular(&state, path_name(&record)?, 256) {
            Ok(bytes) => bytes,
            // Retained pre-custody receipts have no private publication record.
            Err(error) if error.code == "file_not_found" => return Ok(None),
            Err(error) => return Err(error),
        };
        let identity: PublicationIdentity =
            serde_json::from_slice(&bytes).map_err(|_| rejected("invalid skill publication"))?;
        if identity.parent != DirectoryIdentity::from_file(parent)?
            || identity.target != DirectoryIdentity::from_file(target)?
        {
            return Err(rejected("skill publication custody changed"));
        }
        Ok(Some(identity))
    }

    pub(crate) fn verify_publication(
        evidence: &Path,
        parent: &File,
        target: &File,
    ) -> Result<Option<DirectoryIdentity>> {
        Ok(Self::read_publication(evidence, parent, target)?
            .filter(|identity| !identity.confirmed)
            .and_then(|identity| identity.displaced))
    }

    pub(super) fn confirm_exchange(
        evidence: &Path,
        parent: &File,
        target: &File,
        displaced: &File,
    ) -> Result<()> {
        let mut record = Self::read_publication(evidence, parent, target)?
            .ok_or_else(|| rejected("skill exchange record is absent"))?;
        if record.displaced != Some(DirectoryIdentity::from_file(displaced)?) {
            return Err(rejected("skill displaced directory changed"));
        }
        record.confirmed = true;
        Self::write_publication(evidence, &record)
    }

    fn entry_record(&self, entry: &str) -> PathBuf {
        self.evidence
            .with_file_name(format!("{}.json", self.cleanup_name(entry)))
    }

    pub(super) fn remember_entry(&self, entry: &str, directory: &File) -> Result<()> {
        let identity = DirectoryIdentity::from_file(directory)?;
        publish_record(
            &self.entry_record(entry),
            &serde_json::to_vec(&identity).expect("serializable directory identity"),
        )
    }

    pub(super) fn forget_entry(&self, entry: &str) -> Result<()> {
        remove_record(&self.entry_record(entry))
    }

    pub(super) fn copy_location(&self, entry: &str) -> (&File, String) {
        (&self.private, self.cleanup_name(&format!("copy-{entry}")))
    }

    fn recorded_entry(&self, entry: &str) -> Result<Option<DirectoryIdentity>> {
        let record = self.entry_record(entry);
        let state = tree::directory(record.parent().expect("evidence parent"))?;
        match fd::read_regular(&state, path_name(&record)?, 128) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| rejected("invalid skill entry custody")),
            Err(error) if error.code == "file_not_found" => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) fn clean_extraction(&self) -> Result<()> {
        let Some(identity) = self.recorded_entry("extract")? else {
            return Ok(());
        };
        let state = tree::directory(self.evidence.parent().expect("evidence parent"))?;
        let scratch = self.extraction_name();
        let isolated = format!("{scratch}-cleanup");
        isolate(&state, &scratch, &state, &isolated, identity)?;
        reclaim(&state, &isolated, identity)?;
        self.forget_entry("extract")
    }

    pub(crate) fn publish(&self, entry: &str, expected: &File, target: &Path) -> Result<()> {
        self.require_current()?;
        if target.parent() != self.path.parent() {
            return Err(rejected("skill target escaped its stage parent"));
        }
        let directory = self.open()?;
        tree::require_child(&directory, entry, expected)?;
        let target_name = path_name(target)?;
        Self::record_publication(&self.evidence, &self.parent, expected, None)?;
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

    pub(crate) fn clean(&self, evidence: &Path) -> Result<()> {
        let private = &self.private;
        let expected = DirectoryIdentity(self.identity.device, self.identity.inode);
        let cleanup = self.cleanup_name("stage");
        let pending = path_name(&self.pending)?;
        let name = path_name(&self.path)?;
        self.clean_extraction()?;
        for entry in ["candidate", "previous", "new"] {
            if let Some(identity) = self.recorded_entry(entry)? {
                self.clean_entry(entry, identity, |_| true)?;
                self.forget_entry(entry)?;
            }
        }
        for (parent, candidate) in [(&self.parent, name), (private, pending)] {
            remove_empty(private, &cleanup, expected)?;
            if let Some(directory) = open_entry(parent, candidate)? {
                if DirectoryIdentity::from_file(&directory)? == expected
                    && fd::names(&directory)?.is_empty()
                {
                    isolate(parent, candidate, private, &cleanup, expected)?;
                    remove_empty(private, &cleanup, expected)?;
                }
            }
        }
        remove_record(evidence)?;
        remove_record(&evidence.with_extension("allocate"))
    }

    fn cleanup_name(&self, kind: &str) -> String {
        format!(
            "{}-{:x}-{:x}-{:x}-{kind}",
            self.pending
                .file_name()
                .expect("pending stage name")
                .to_string_lossy(),
            self.identity.device,
            self.identity.inode,
            self.identity.attempt
        )
    }

    pub(super) fn clean_entry(
        &self,
        entry: &str,
        expected: DirectoryIdentity,
        matches_content: impl Fn(&File) -> bool,
    ) -> Result<()> {
        let private = &self.private;
        let isolated_name = self.cleanup_name(entry);
        let observed = |parent: &File, name: &str| -> Result<Option<File>> {
            let Some(directory) = open_entry(parent, name)? else {
                return Ok(None);
            };
            if DirectoryIdentity::from_file(&directory)? == expected && matches_content(&directory)
            {
                Ok(Some(directory))
            } else {
                Ok(None)
            }
        };
        if let Some(isolated) = observed(private, &isolated_name)? {
            remove_tree(private, &isolated_name, &isolated, 0)?;
        }
        let (_, copy_name) = self.copy_location(entry);
        if let Some(copy) = observed(private, &copy_name)? {
            remove_tree(private, &copy_name, &copy, 0)?;
        }
        if let Some(stage) = open_entry(&self.parent, path_name(&self.path)?)? {
            if self.identity.matches(&stage.metadata().map_err(io_error)?)
                && observed(&stage, entry)?.is_some()
            {
                isolate(&stage, entry, private, &isolated_name, expected)?;
                if let Some(isolated) = observed(private, &isolated_name)? {
                    remove_tree(private, &isolated_name, &isolated, 0)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn clean_empty(&self, evidence: &Path) -> Result<()> {
        let cleanup = self.cleanup_name("settled");
        let expected = DirectoryIdentity(self.identity.device, self.identity.inode);
        if self
            .open()
            .is_ok_and(|directory| fd::names(&directory).is_ok_and(|entries| entries.is_empty()))
        {
            isolate(
                &self.parent,
                path_name(&self.path)?,
                &self.private,
                &cleanup,
                expected,
            )?;
        }
        if let Some(directory) = open_entry(&self.private, &cleanup)? {
            if DirectoryIdentity::from_file(&directory)? != expected {
                return Err(rejected("skill cleanup isolation is occupied"));
            }
            unlink(&self.private, &cleanup, libc::AT_REMOVEDIR)?;
            self.private.sync_all().map_err(io_error)?;
            for entry in ["previous", "new"] {
                self.forget_entry(entry)?;
            }
            remove_record(evidence)?;
            remove_record(&evidence.with_extension("allocate"))?;
        }
        Ok(())
    }
}

fn remove_empty(parent: &File, name: &str, expected: DirectoryIdentity) -> Result<()> {
    if let Some(directory) = open_entry(parent, name)? {
        if DirectoryIdentity::from_file(&directory)? == expected
            && fd::names(&directory)?.is_empty()
        {
            unlink(parent, name, libc::AT_REMOVEDIR)?;
            parent.sync_all().map_err(io_error)?;
        }
    }
    Ok(())
}

fn stage_changed() -> RuntimeError {
    RuntimeError::unavailable(
        "agent_skill_install_unavailable",
        "skill stage custody changed",
    )
}

fn allocation_record(private: &File) -> Result<Vec<u8>> {
    let DirectoryIdentity(device, inode) = DirectoryIdentity::from_file(private)?;
    Ok(format!("{device}:{inode}").into_bytes())
}

fn validate_allocation(evidence: &Path, private: &File) -> Result<bool> {
    let parent = directory(evidence.parent().expect("evidence parent"))?;
    let allocation = evidence.with_extension("allocate");
    match fd::read_regular(&parent, path_name(&allocation)?, 64) {
        Ok(bytes) if bytes == allocation_record(private)? => Ok(true),
        Ok(_) => Err(rejected(
            "skill allocation belongs to a different staging root",
        )),
        Err(error) if error.code == "file_not_found" => Ok(false),
        Err(error) => Err(error),
    }
}

fn path_name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| rejected("invalid skill stage name"))
}

fn remove_record(path: &Path) -> Result<()> {
    match crate::fs_durability::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std_io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}

fn read_cursor(path: &Path) -> Result<usize> {
    let directory = tree::directory(path.parent().expect("evidence parent"))?;
    match fd::read_regular(&directory, path_name(path)?, 32) {
        Ok(bytes) => std::str::from_utf8(&bytes)
            .ok()
            .and_then(|index| index.parse().ok())
            .ok_or_else(|| rejected("invalid skill stage search cursor")),
        Err(error) if error.code == "file_not_found" => Ok(0),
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

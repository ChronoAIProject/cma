use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::workspace_source::trash::OwnedPath;
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{PreparedAgentResources, WorktreeTarget};
use cma_runtime_wire::ConversationId;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

const MAX_SLOT_RECORD: u64 = 16 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::supervisor) struct SlotBinding {
    pub slot: AgentSlot,
    pub workspace: String,
    pub worktree: WorktreeTarget,
    pub operation: String,
    pub resources: Option<PreparedAgentResources>,
    pub home_identity: Option<DirectoryIdentity>,
    pub home_plan_digest: Option<String>,
    pub home_adoption: Option<HomeAdoption>,
    pub worktree_identity: Option<DirectoryIdentity>,
    #[serde(default)]
    pub worktree_stage_attempt: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub worktree_conflict_cleanup: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_refusal: Option<super::super::agent_resources::CheckoutRefusal>,
    pub registration: Option<(PathBuf, DirectoryIdentity)>,
    pub conversation: Option<ConversationId>,
    pub writer: Option<SlotWriter>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::supervisor) struct HomeAdoption {
    pub operation: String,
    pub replacement: DirectoryIdentity,
    pub plan_digest: String,
    // The preceding format persisted an adoption only after copying the home.
    #[serde(default = "historical_adoption_populated")]
    pub populated: bool,
    #[serde(default)]
    pub stage_attempt: u32,
}

fn historical_adoption_populated() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::supervisor) struct SlotWriter {
    pub boot: String,
    pub operation: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::supervisor) struct DirectoryIdentity {
    device: u64,
    inode: u64,
}

impl DirectoryIdentity {
    // formal: no decision — Return the inode already observed on the Home filesystem.
    pub(in crate::supervisor) fn inode(self) -> u64 {
        self.inode
    }

    pub(in crate::supervisor) fn on_home(
        home: &Path,
        metadata: &std::fs::Metadata,
    ) -> Result<Self> {
        let root = std::fs::symlink_metadata(home).map_err(slot_record_io)?;
        if !root.is_dir() || !metadata.is_dir() || metadata.dev() != root.dev() {
            return Err(invalid_slot_record());
        }
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }

    pub(in crate::supervisor) fn inspect(home: &Path, path: &Path) -> Result<Option<Self>> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => Self::on_home(home, &metadata).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(slot_record_io(error)),
        }
    }

    // The device in a retained record belongs to its writer's mount namespace.
    // The observation already proves membership in the current home filesystem.
    pub(in crate::supervisor) fn matches_observed(self, observed: Option<Self>) -> bool {
        observed.is_some_and(|current| current.inode == self.inode)
    }

    pub(in crate::supervisor) fn require_directory(
        self,
        home: &Path,
        directory: &std::fs::File,
    ) -> Result<()> {
        let current = Self::on_home(home, &directory.metadata().map_err(slot_record_io)?)?;
        if self.matches_observed(Some(current)) {
            Ok(())
        } else {
            Err(invalid_slot_record())
        }
    }

    pub(in crate::supervisor) fn require(self, home: &Path, path: &Path) -> Result<()> {
        if self.matches_observed(Self::inspect(home, path)?) {
            Ok(())
        } else {
            Err(invalid_slot_record())
        }
    }
}

impl SlotBinding {
    pub(in crate::supervisor) fn same_writer_lineage(&self, previous: &Self) -> bool {
        self.slot == previous.slot
            && self.workspace == previous.workspace
            && self.worktree == previous.worktree
            && self.operation == previous.operation
            && self.resources == previous.resources
            && self.worktree_identity == previous.worktree_identity
            && self.worktree_stage_attempt == previous.worktree_stage_attempt
            && self.worktree_conflict_cleanup == previous.worktree_conflict_cleanup
            && self.checkout_refusal == previous.checkout_refusal
            && self.home_identity == previous.home_identity
            && self.home_plan_digest == previous.home_plan_digest
            && self.registration == previous.registration
            && self.conversation == previous.conversation
            && self.writer == previous.writer
            && self.home_adoption == previous.home_adoption
    }

    pub(in crate::supervisor) fn require_workspace(&self, workspace: &str) -> Result<()> {
        if self.workspace != workspace {
            return Err(invalid_slot_record());
        }
        Ok(())
    }

    pub(in crate::supervisor) fn worktree_operation(&self) -> Result<&str> {
        let Some(resources) = &self.resources else {
            return Ok(&self.operation);
        };
        let prefix = crate::worktree::slot_branch(&self.worktree.name, "");
        resources
            .branch
            .strip_prefix(&prefix)
            .filter(|operation| {
                operation.len() == 64
                    && operation
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
            .ok_or_else(invalid_slot_record)
    }

    pub(in crate::supervisor) fn publish_initial_home(
        mut self,
        config: &RuntimeConfig,
        plan: &cma_runtime_wire::agent::AgentHomePlan,
        writer: Option<SlotWriter>,
    ) -> Result<Self> {
        let adoption = self.home_adoption.take().ok_or_else(invalid_slot_record)?;
        if self.home_identity.is_some()
            || !adoption.populated
            || adoption.operation != plan.operation_id
            || adoption.plan_digest != plan.request_sha256
        {
            return Err(invalid_slot_record());
        }
        let home = config.agent_home(self.slot.as_str());
        if DirectoryIdentity::inspect(&config.home, &home)?.is_none() {
            let staging = crate::agent_home::adoption_stage_path(
                config,
                self.slot.as_str(),
                &adoption.operation,
                adoption.stage_attempt,
            );
            adoption.replacement.require(&config.home, &staging)?;
            crate::agent_home::StagedHome {
                staging,
                target: home,
            }
            .publish_unsynced()?;
        } else {
            adoption.replacement.require(&config.home, &home)?;
        }
        self.home_identity = Some(adoption.replacement);
        self.home_plan_digest = Some(adoption.plan_digest);
        if writer.is_some() {
            self.writer = writer;
        }
        self.write(config)?;
        Ok(self)
    }

    pub(in crate::supervisor) fn publish_home_adoption(
        mut self,
        config: &RuntimeConfig,
    ) -> Result<()> {
        let adoption = self.home_adoption.take().ok_or_else(invalid_slot_record)?;
        if !adoption.populated {
            return Err(invalid_slot_record());
        }
        let previous = self.home_identity.ok_or_else(invalid_slot_record)?;
        let home = config.agent_home(self.slot.as_str());
        let stage = crate::agent_home::adoption_stage_path(
            config,
            self.slot.as_str(),
            &adoption.operation,
            adoption.stage_attempt,
        );
        let parent = home.parent().ok_or_else(invalid_slot_record)?;
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(parent)
            .map_err(slot_record_io)?;
        if previous.matches_observed(DirectoryIdentity::inspect(&config.home, &home)?) {
            adoption.replacement.require(&config.home, &stage)?;
            let name = stage.file_name().ok_or_else(invalid_slot_record)?;
            let name = std::ffi::CString::new(name.as_encoded_bytes())
                .map_err(|_| invalid_slot_record())?;
            crate::agent_skill_upgrade::exchange_entries(&directory, &name, &directory, c"home")
                .map_err(slot_record_io)?;
        }
        adoption.replacement.require(&config.home, &home)?;
        directory.sync_all().map_err(slot_record_io)?;
        if let Some(retired) = owned_if_present(&config.home, &stage, Some(previous))? {
            crate::workspace_source::trash::atomic_move_to_trash(
                &config.home,
                &retired,
                &adoption.operation,
            )?;
        }
        self.home_identity = Some(adoption.replacement);
        self.home_plan_digest = Some(adoption.plan_digest);
        self.operation = adoption.operation;
        self.write(config)
    }

    pub(in crate::supervisor) fn read(
        config: &RuntimeConfig,
        slot: &AgentSlot,
    ) -> Result<Option<Self>> {
        let record = slot_record(config, slot)?;
        Self::read_record(&config.home, slot, &record)
    }

    pub(in crate::supervisor) fn read_record(
        home: &Path,
        slot: &AgentSlot,
        record: &Path,
    ) -> Result<Option<Self>> {
        let parent = record.parent().expect("slot record has an agent directory");
        if !crate::agent_home::existing_parents_are_directories(home, parent)? {
            return Ok(None);
        }
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(record)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(slot_record_io(error)),
        };
        let metadata = file.metadata().map_err(slot_record_io)?;
        if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > MAX_SLOT_RECORD {
            return Err(invalid_slot_record());
        }
        let binding: Self = serde_json::from_reader(file.take(MAX_SLOT_RECORD + 1))
            .map_err(|_| invalid_slot_record())?;
        if &binding.slot != slot {
            return Err(invalid_slot_record());
        }
        binding.require_resource_paths(home, parent)?;
        Ok(Some(binding))
    }

    pub(in crate::supervisor) fn remove(config: &RuntimeConfig, slot: &AgentSlot) -> Result<()> {
        crate::fs_durability::remove_file(&slot_record(config, slot)?).map_err(slot_record_io)
    }

    /// The caller holds the admitted slot effect through the publication.
    pub(in crate::supervisor) fn write(&self, config: &RuntimeConfig) -> Result<()> {
        self.write_with_dirty_dirs(config, std::collections::BTreeSet::new())
    }

    pub(in crate::supervisor) fn write_with_dirty_dirs(
        &self,
        config: &RuntimeConfig,
        mut dirty: std::collections::BTreeSet<PathBuf>,
    ) -> Result<()> {
        let staged = self.stage_write_with_dirty_dirs(config, &mut dirty)?;
        let dirs: Vec<PathBuf> = dirty.into_iter().collect();
        crate::fs_durability::sync_files_and_dirs(&[staged.file], &dirs).map_err(slot_record_io)?;
        crate::fs_durability::rename(&staged.staged, &staged.record).map_err(slot_record_io)
    }

    pub(in crate::supervisor) fn stage_write(
        &self,
        config: &RuntimeConfig,
    ) -> Result<StagedSlotRecord> {
        let mut dirty = std::collections::BTreeSet::new();
        let staged = self.stage_write_with_dirty_dirs(config, &mut dirty)?;
        crate::fs_durability::sync_dir_set(dirty).map_err(slot_record_io)?;
        Ok(staged)
    }

    pub(in crate::supervisor) fn stage_write_with_dirty_dirs(
        &self,
        config: &RuntimeConfig,
        dirty: &mut std::collections::BTreeSet<PathBuf>,
    ) -> Result<StagedSlotRecord> {
        let record = slot_record(config, &self.slot)?;
        let parent = record.parent().expect("slot record has an agent directory");
        crate::agent_home::ensure_parents_deferred(&config.home, parent, dirty)?;
        let staged = parent.join("slot.json.pending");
        let bytes = serde_json::to_vec(self).map_err(|_| invalid_slot_record())?;
        if bytes.len() as u64 > MAX_SLOT_RECORD {
            return Err(invalid_slot_record());
        }
        match std::fs::symlink_metadata(&staged) {
            Ok(metadata) if metadata.is_file() && metadata.nlink() == 1 => {
                crate::fs_durability::remove_file(&staged).map_err(slot_record_io)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(slot_record_io(error)),
            Ok(_) => return Err(invalid_slot_record()),
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged)
            .map_err(slot_record_io)?;
        file.write_all(&bytes).map_err(slot_record_io)?;
        Ok(StagedSlotRecord {
            staged,
            record,
            file,
        })
    }

    pub(in crate::supervisor) fn worktree_stage(&self, home: &Path) -> Result<PathBuf> {
        let stage = worktree_stage(home, self.worktree_operation()?)?;
        if self.worktree_stage_attempt == 0 {
            return Ok(stage);
        }
        Ok(stage.with_extension(self.worktree_stage_attempt.to_string()))
    }
}

pub(in crate::supervisor) struct StagedSlotRecord {
    pub(in crate::supervisor) staged: PathBuf,
    pub(in crate::supervisor) record: PathBuf,
    pub(in crate::supervisor) file: std::fs::File,
}

impl StagedSlotRecord {
    pub(in crate::supervisor) fn commit(self) -> Result<()> {
        self.file.sync_all().map_err(slot_record_io)?;
        crate::fs_durability::rename(&self.staged, &self.record).map_err(slot_record_io)
    }
}

fn slot_record(config: &RuntimeConfig, slot: &AgentSlot) -> Result<PathBuf> {
    crate::paths::safe_component(slot.as_str(), "agent slot")?;
    let home = config.agent_home(slot.as_str());
    Ok(home
        .parent()
        .expect("agent home has a slot directory")
        .join("slot.json"))
}

pub(in crate::supervisor) fn invalid_slot_record() -> RuntimeError {
    RuntimeError::rejected(
        "agent_slot_identity_changed",
        "slot artifacts do not match their recorded lineage",
    )
}

pub(in crate::supervisor) fn slot_record_io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("agent_slot_record_unavailable", error.to_string())
}

pub(in crate::supervisor) fn owned_if_present(
    root: &Path,
    path: &Path,
    expected: Option<DirectoryIdentity>,
) -> Result<Option<OwnedPath>> {
    match DirectoryIdentity::inspect(root, path)? {
        Some(observed) if expected.is_some_and(|saved| saved.matches_observed(Some(observed))) => {
            OwnedPath::capture(root, path).map(Some)
        }
        None => Ok(None),
        Some(_) => Err(invalid_slot_record()),
    }
}

/// Resolve both sides of Git's registration before removing a slot Worktree.
/// A path with an unrelated or dangling Git link cannot supply custody.
pub(in crate::supervisor) fn slot_registration(
    home: &Path,
    target: &WorktreeTarget,
    worktree: &Path,
    operation: &str,
) -> Result<Option<PathBuf>> {
    crate::paths::safe_component(&target.workspace, "workspace name")?;
    crate::paths::safe_component(&target.name, "worktree name")?;
    let repository = home.join(&target.workspace);
    let parent = repository.join(".worktrees");
    if !crate::worktree::repository_exists(&repository)?
        || !crate::worktree::real_directory_or_absent(&parent)?
        || !crate::worktree::real_directory_or_absent(worktree)?
    {
        return Ok(None);
    }
    let gitlink = worktree.join(".git");
    let administrative_parent = repository.join(".git/worktrees");
    let invalid = invalid_slot_record;
    if !crate::worktree::real_file(&gitlink)?
        || !crate::worktree::real_directory_or_absent(&administrative_parent)?
    {
        return Err(invalid());
    }
    let registration = std::fs::read_to_string(&gitlink).map_err(|error| {
        RuntimeError::unavailable("worktree_registration_io", error.to_string())
    })?;
    let name = registration
        .strip_prefix("gitdir: ")
        .and_then(|path| {
            Path::new(path.trim_end())
                .strip_prefix(&administrative_parent)
                .ok()
        })
        .filter(|path| path.components().count() == 1)
        .and_then(Path::to_str)
        .ok_or_else(invalid)?;
    crate::paths::safe_component(name, "Git registration name")?;
    let administrative = administrative_parent.join(name);
    let reverse_link = administrative.join("gitdir");
    if !crate::worktree::real_directory_or_absent(&administrative)?
        || !crate::worktree::real_file(&reverse_link)?
    {
        return Err(invalid());
    }
    let reverse_link = std::fs::read_to_string(reverse_link).map_err(|error| {
        RuntimeError::unavailable("worktree_registration_io", error.to_string())
    })?;
    if Path::new(reverse_link.trim_end()) != gitlink {
        return Err(invalid());
    }
    let locked = administrative.join("locked");
    if !crate::worktree::real_file(&locked)?
        || std::fs::read_to_string(locked)
            .map_err(slot_record_io)?
            .trim_end()
            != operation
    {
        return Err(invalid());
    }
    Ok(Some(administrative))
}

pub(in crate::supervisor) fn worktree_stage(home: &Path, operation: &str) -> Result<PathBuf> {
    crate::paths::safe_component(operation, "worktree operation ID")?;
    Ok(home.join(".cma/staging").join(operation).join("worktree"))
}

pub(in crate::supervisor) async fn remove_slot_branch(
    config: &RuntimeConfig,
    binding: &SlotBinding,
) -> Result<()> {
    use crate::workspace_removal_paths::{inspect_live, Presence};
    let Some(resources) = &binding.resources else {
        return Ok(());
    };
    if inspect_live(
        &config.home,
        &binding.workspace,
        &binding.worktree.workspace,
    )? != Presence::Original
    {
        return Ok(());
    }
    let branch =
        crate::worktree::slot_branch(&binding.worktree.name, binding.worktree_operation()?);
    let reference = format!("refs/heads/{branch}");
    let git = crate::git::GitRunner::new(config.allow_local_git);
    let repository = config.home.join(&binding.worktree.workspace);
    let observed = git
        .checked(
            &repository,
            ["for-each-ref", "--format=%(objectname)", &reference],
            "read isolated slot branch",
        )
        .await?;
    let commit = observed.stdout.trim();
    if commit == resources.base_commit
        && super::Supervisor::matches_slot_branch(
            &git,
            &repository,
            &reference,
            binding.worktree_operation()?,
            commit,
        )
        .await?
    {
        git.checked(
            &repository,
            ["update-ref", "--no-deref", "-d", &reference, commit],
            "remove isolated slot branch",
        )
        .await?;
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn retained_directory_identity_rejects_equal_inode_on_another_filesystem() {
    let home = Path::new("/dev/shm");
    let other = Path::new("/proc");
    let foreign = DirectoryIdentity::inspect(other, other).unwrap().unwrap();
    let original = DirectoryIdentity {
        device: std::fs::metadata(home).unwrap().dev(),
        inode: foreign.inode,
    };
    assert_ne!(original.device, foreign.device);
    assert_eq!(
        original.require(home, other).unwrap_err().code,
        "agent_slot_identity_changed"
    );
    assert_eq!(
        DirectoryIdentity::inspect(home, other).unwrap_err().code,
        "agent_slot_identity_changed"
    );
}

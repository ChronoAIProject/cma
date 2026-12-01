use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::workspace_source::trash::OwnedPath;
use layer3_adapter::wire::v4::{PreparedAgentResources, WorktreeTarget};
use layer3_adapter::{AgentSlot, ConversationId};
use serde::{Deserialize, Serialize};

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
    pub registration: Option<(PathBuf, DirectoryIdentity)>,
    pub conversation: Option<ConversationId>,
    pub writer: Option<SlotWriter>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::supervisor) struct HomeAdoption {
    pub operation: String,
    pub replacement: DirectoryIdentity,
    pub plan_digest: String,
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
    pub(in crate::supervisor) fn inspect(path: &Path) -> Result<Option<Self>> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_dir() => Ok(Some(Self {
                device: metadata.dev(),
                inode: metadata.ino(),
            })),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Ok(_) => Err(invalid_slot_record()),
            Err(error) => Err(slot_record_io(error)),
        }
    }

    pub(in crate::supervisor) fn require(self, path: &Path) -> Result<()> {
        match Self::inspect(path)? {
            Some(observed) if observed == self => Ok(()),
            _ => Err(invalid_slot_record()),
        }
    }
}

impl SlotBinding {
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

    pub(in crate::supervisor) fn publish_home_adoption(
        mut self,
        config: &RuntimeConfig,
    ) -> Result<()> {
        let adoption = self.home_adoption.take().ok_or_else(invalid_slot_record)?;
        let previous = self.home_identity.ok_or_else(invalid_slot_record)?;
        let home = config.agent_home(self.slot.as_str());
        let stage =
            crate::agent_home::staging_path(config, self.slot.as_str(), &adoption.operation);
        let parent = home.parent().ok_or_else(invalid_slot_record)?;
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(parent)
            .map_err(slot_record_io)?;
        if DirectoryIdentity::inspect(&home)? == Some(previous) {
            adoption.replacement.require(&stage)?;
            let name = stage.file_name().ok_or_else(invalid_slot_record)?;
            let name = std::ffi::CString::new(name.as_encoded_bytes())
                .map_err(|_| invalid_slot_record())?;
            crate::agent_skill_upgrade::exchange_entries(&directory, &name, &directory, c"home")
                .map_err(slot_record_io)?;
        }
        adoption.replacement.require(&home)?;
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

    fn read_record(home: &Path, slot: &AgentSlot, record: &Path) -> Result<Option<Self>> {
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
        Ok(Some(binding))
    }

    /// The caller holds the admitted slot effect through the publication.
    pub(in crate::supervisor) fn write(&self, config: &RuntimeConfig) -> Result<()> {
        let record = slot_record(config, &self.slot)?;
        let parent = record.parent().expect("slot record has an agent directory");
        crate::agent_home::ensure_parents(&config.home, parent)?;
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
        file.sync_all().map_err(slot_record_io)?;
        crate::fs_durability::rename(&staged, &record).map_err(slot_record_io)
    }
}

impl super::Supervisor {
    pub(crate) fn matches_retained_worktree(
        home: &Path,
        workspace: &str,
        name: &str,
        incarnation_id: &str,
    ) -> Result<bool> {
        let tree = crate::worktree::expected_path(home, workspace, name);
        if !crate::agent_home::existing_parents_are_directories(home, &tree)? {
            return Ok(false);
        }
        let identity = DirectoryIdentity::inspect(&tree)?.ok_or_else(invalid_slot_record)?;
        let root = home.join(".cma/agents");
        let unconfirmed = || {
            RuntimeError::rejected(
                "worktree_incarnation_unconfirmed",
                "the current Worktree lacks exact retained incarnation evidence",
            )
        };
        if !crate::agent_home::existing_parents_are_directories(home, &root)? {
            return Err(unconfirmed());
        }
        let mut outcome = None;
        for entry in std::fs::read_dir(&root).map_err(slot_record_io)? {
            let entry = entry.map_err(slot_record_io)?;
            let name_on_disk = entry.file_name();
            let slot = name_on_disk.to_str().ok_or_else(unconfirmed)?;
            let slot = AgentSlot::new(slot);
            let Some(binding) =
                SlotBinding::read_record(home, &slot, &entry.path().join("slot.json"))?
            else {
                continue;
            };
            if binding.worktree.workspace != workspace
                || binding.worktree.name != name
                || binding.worktree_identity != Some(identity)
            {
                continue;
            }
            let operation = binding.worktree_operation()?;
            let (registration, identity) = binding.registration.as_ref().ok_or_else(unconfirmed)?;
            identity.require(registration)?;
            if slot_registration(home, &binding.worktree, &tree, operation)?.as_ref()
                != Some(registration)
                || outcome.replace(operation == incarnation_id).is_some()
            {
                return Err(unconfirmed());
            }
        }
        outcome.ok_or_else(unconfirmed)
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

fn slot_record_io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("agent_slot_record_unavailable", error.to_string())
}

pub(in crate::supervisor) fn owned_if_present(
    root: &Path,
    path: &Path,
    expected: Option<DirectoryIdentity>,
) -> Result<Option<OwnedPath>> {
    match DirectoryIdentity::inspect(path)? {
        Some(observed) if expected == Some(observed) => OwnedPath::capture(root, path).map(Some),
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

pub(in crate::supervisor) async fn inspect_staged_worktree(
    config: &RuntimeConfig,
    target: &WorktreeTarget,
    stage: &Path,
    operation: &str,
) -> Result<Option<crate::worktree::AddedWorktree>> {
    if slot_registration(&config.home, target, stage, operation)?.is_none() {
        return Ok(None);
    }
    let git = crate::git::GitRunner::new(config.allow_local_git);
    let branch = crate::worktree::slot_branch(&target.name, operation);
    let actual = git
        .checked(
            stage,
            ["symbolic-ref", "--short", "HEAD"],
            "verify staged slot branch",
        )
        .await?;
    if actual.stdout.trim() != branch {
        return Err(invalid_slot_record());
    }
    let base_commit = crate::workspace_source::resolve_commit(stage, &git, "HEAD").await?;
    Ok(Some(crate::worktree::AddedWorktree {
        path: stage.to_path_buf(),
        branch,
        base_commit,
    }))
}

pub(in crate::supervisor) fn publish_worktree(
    config: &RuntimeConfig,
    binding: &SlotBinding,
    target: &Path,
) -> Result<()> {
    let stage = worktree_stage(&config.home, binding.worktree_operation()?)?;
    let identity = binding.worktree_identity.ok_or_else(invalid_slot_record)?;
    let (metadata, registered) = binding
        .registration
        .as_ref()
        .ok_or_else(invalid_slot_record)?;
    registered.require(metadata)?;
    if DirectoryIdentity::inspect(target)?.is_none() {
        identity.require(&stage)?;
        crate::fs_durability::rename_noreplace(&stage, target).map_err(slot_record_io)?;
    }
    identity.require(target)?;
    let canonical = target.join(".git");
    let reverse = metadata.join("gitdir");
    if !crate::worktree::real_file(&reverse)? {
        return Err(invalid_slot_record());
    }
    let recorded = std::fs::read_to_string(&reverse).map_err(slot_record_io)?;
    if Path::new(recorded.trim_end()) == canonical {
        return Ok(());
    }
    if Path::new(recorded.trim_end()) != stage.join(".git") {
        return Err(invalid_slot_record());
    }
    let staged = metadata.join("gitdir.cma-stage");
    let path = canonical.to_str().ok_or_else(invalid_slot_record)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&staged)
        .map_err(slot_record_io)?;
    writeln!(file, "{path}").map_err(slot_record_io)?;
    file.sync_all().map_err(slot_record_io)?;
    crate::fs_durability::rename(&staged, &reverse).map_err(slot_record_io)
}

pub(in crate::supervisor) async fn remove_slot_branch(
    config: &RuntimeConfig,
    binding: &SlotBinding,
) -> Result<()> {
    use crate::workspace_removal_paths::{inspect_live, Presence};

    if binding.registration.is_none()
        || inspect_live(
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
    if !commit.is_empty() {
        git.checked(
            &repository,
            ["update-ref", "--no-deref", "-d", &reference, commit],
            "remove isolated slot branch",
        )
        .await?;
    }
    Ok(())
}

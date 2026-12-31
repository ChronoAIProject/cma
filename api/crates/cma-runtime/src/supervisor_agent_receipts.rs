use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::workspace_source::trash::OwnedPath;
use cma_runtime::slot_receipt_rules::{
    initial_slot_adoption, owned_slot_path, pending_slot_receipt, slot_capture_identity_matches, slot_branch_base,
    slot_home_directory, slot_lineage_matches, slot_observed_inode, slot_receipt_file,
    slot_receipt_owner, slot_receipt_size, slot_stage_attempt, slot_worktree_operation,
    OwnedSlotPath, PendingReceipt, SlotLineageField, SlotOperation, MAX_SLOT_RECORD,
};
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{PreparedAgentResources, WorktreeTarget};
use cma_runtime_wire::ConversationId;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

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

// formal: no decision — Supply the fixed default for a receipt from the previous format.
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
    // formal: core — Observe the filesystem and check current home device membership. | slot_receipt_rules::slot_home_directory
    pub(in crate::supervisor) fn on_home(
        home: &Path,
        metadata: &std::fs::Metadata,
    ) -> Result<Self> {
        let root = std::fs::symlink_metadata(home).map_err(slot_record_io)?;
        if !slot_home_directory(root.is_dir(), metadata.is_dir(), root.dev(), metadata.dev()) {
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
    // formal: core — Project the actual inode after current home membership was checked. | slot_receipt_rules::slot_observed_inode
    pub(in crate::supervisor) fn matches_observed(self, observed: Option<Self>) -> bool {
        slot_observed_inode(self.inode, observed.map(|current| current.inode))
    }

    // formal: core — Read the opened directory metadata and check the retained inode. | slot_receipt_rules::slot_observed_inode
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

    // formal: core — Read the pathname metadata and check the retained inode. | slot_receipt_rules::slot_observed_inode
    pub(in crate::supervisor) fn require(self, home: &Path, path: &Path) -> Result<()> {
        if self.matches_observed(Self::inspect(home, path)?) {
            Ok(())
        } else {
            Err(invalid_slot_record())
        }
    }
}

impl SlotBinding {
    // formal: core — Compare every retained writer lineage field through the checked rule. | slot_receipt_rules::slot_lineage_matches
    pub(in crate::supervisor) fn same_writer_lineage(&self, previous: &Self) -> bool {
        let current_path = self
            .registration
            .as_ref()
            .map(|(path, _)| crate::paths::path_parts(path));
        let previous_path = previous
            .registration
            .as_ref()
            .map(|(path, _)| crate::paths::path_parts(path));
        slot_lineage_matches(
            &self.writer_lineage_fields(current_path.as_deref()),
            &previous.writer_lineage_fields(previous_path.as_deref()),
        )
    }

    // formal: no decision — Project the original retained identities and presence tags in a fixed order.
    fn writer_lineage_fields<'a>(
        &'a self,
        registration_path: Option<&'a [cma_runtime::filesystem_rules::PathPart<'a>]>,
    ) -> Vec<SlotLineageField<'a>> {
        use SlotLineageField::*;
        let optional_text =
            |text: Option<&'a str>| text.map_or(Absent, |text| Text(text.as_bytes()));
        let optional_directory = |identity: Option<DirectoryIdentity>| {
            identity.map_or(Absent, |identity| {
                Directory(identity.device, identity.inode)
            })
        };
        let mut fields = vec![
            Text(self.slot.as_str().as_bytes()),
            Text(self.workspace.as_bytes()),
            Text(self.worktree.workspace.as_bytes()),
            Text(self.worktree.name.as_bytes()),
            Text(self.operation.as_bytes()),
            optional_directory(self.worktree_identity),
            Number(u64::from(self.worktree_stage_attempt)),
            Flag(self.worktree_conflict_cleanup),
            optional_directory(self.home_identity),
            optional_text(self.home_plan_digest.as_deref()),
            optional_text(self.conversation.as_ref().map(|id| id.0.as_ref())),
        ];
        append_lineage_section(
            &mut fields,
            self.resources.as_ref().map(|resources| {
                [
                    Present,
                    Text(resources.agent_id.as_str().as_bytes()),
                    Text(resources.worktree_path.as_bytes()),
                    Text(resources.branch.as_bytes()),
                    Text(resources.base_commit.as_bytes()),
                    Text(resources.home.as_bytes()),
                ]
            }),
        );
        append_lineage_section(
            &mut fields,
            self.checkout_refusal.as_ref().map(|refusal| {
                [
                    Present,
                    Number(refusal.authority_fence),
                    Text(refusal.detail.as_bytes()),
                ]
            }),
        );
        append_lineage_section(
            &mut fields,
            self.registration.as_ref().map(|(_, identity)| {
                [
                    Present,
                    Path(registration_path.expect("projected registration path")),
                    Directory(identity.device, identity.inode),
                ]
            }),
        );
        append_lineage_section(
            &mut fields,
            self.writer.as_ref().map(|writer| {
                [
                    Present,
                    Text(writer.boot.as_bytes()),
                    Text(writer.operation.as_bytes()),
                ]
            }),
        );
        append_lineage_section(
            &mut fields,
            self.home_adoption.as_ref().map(|adoption| {
                [
                    Present,
                    Text(adoption.operation.as_bytes()),
                    Directory(adoption.replacement.device, adoption.replacement.inode),
                    Text(adoption.plan_digest.as_bytes()),
                    Flag(adoption.populated),
                    Number(u64::from(adoption.stage_attempt)),
                ]
            }),
        );
        fields
    }

    // formal: core — Require the exact Workspace named in the decoded slot binding. | slot_receipt_rules::slot_receipt_owner
    pub(in crate::supervisor) fn require_workspace(&self, workspace: &str) -> Result<()> {
        if !slot_receipt_owner(self.workspace.as_bytes(), workspace.as_bytes()) {
            return Err(invalid_slot_record());
        }
        Ok(())
    }

    // formal: core — Render the slot prefix and return the checked suffix from the actual branch. | slot_receipt_rules::slot_worktree_operation
    pub(in crate::supervisor) fn worktree_operation(&self) -> Result<&str> {
        let prefix = crate::worktree::slot_branch(&self.worktree.name, "");
        let branch = self
            .resources
            .as_ref()
            .map(|resources| resources.branch.as_str());
        match slot_worktree_operation(branch.map(str::as_bytes), prefix.as_bytes()) {
            SlotOperation::UseRetainedOperation => Ok(&self.operation),
            SlotOperation::UseBranchSuffix(offset) => branch
                .and_then(|branch| branch.get(offset..))
                .ok_or_else(invalid_slot_record),
            SlotOperation::Refuse => Err(invalid_slot_record()),
        }
    }

    pub(in crate::supervisor) fn publish_initial_home(
        mut self,
        config: &RuntimeConfig,
        plan: &cma_runtime_wire::agent::AgentHomePlan,
        writer: Option<SlotWriter>,
    ) -> Result<Self> {
        let adoption = self.home_adoption.take().ok_or_else(invalid_slot_record)?;
        if !initial_slot_adoption(
            self.home_identity.is_some(),
            adoption.populated,
            (
                adoption.operation.as_bytes(),
                adoption.plan_digest.as_bytes(),
            ),
            (plan.operation_id.as_bytes(), plan.request_sha256.as_bytes()),
        ) {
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

    // formal: core — Resolve the slot record and apply the checked receipt admission. | slot_receipt_rules::slot_receipt_file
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
        if !slot_receipt_file(metadata.is_file(), metadata.nlink(), metadata.len()) {
            return Err(invalid_slot_record());
        }
        let binding: Self = serde_json::from_reader(file.take(MAX_SLOT_RECORD + 1))
            .map_err(|_| invalid_slot_record())?;
        if !slot_receipt_owner(binding.slot.as_str().as_bytes(), slot.as_str().as_bytes()) {
            return Err(invalid_slot_record());
        }
        binding.require_resource_paths(home, parent)?;
        Ok(Some(binding))
    }

    // formal: no decision — Remove the journal at the supplied slot's resolved location.
    pub(in crate::supervisor) fn remove(config: &RuntimeConfig, slot: &AgentSlot) -> Result<()> {
        crate::fs_durability::remove_file(&slot_record(config, slot)?).map_err(slot_record_io)
    }

    /// The caller holds the admitted slot effect through the publication.
    // formal: core — Delegate to the checked pending receipt publication with an empty dirty set. | slot_receipt_rules::pending_slot_receipt
    pub(in crate::supervisor) fn write(&self, config: &RuntimeConfig) -> Result<()> {
        self.write_with_dirty_dirs(config, std::collections::BTreeSet::new())
    }

    // formal: core — Stage the checked receipt, sync its dirty directories and rename it. | slot_receipt_rules::pending_slot_receipt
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

    // formal: core — Stage the checked receipt and sync the observed dirty directories. | slot_receipt_rules::pending_slot_receipt
    pub(in crate::supervisor) fn stage_write(
        &self,
        config: &RuntimeConfig,
    ) -> Result<StagedSlotRecord> {
        let mut dirty = std::collections::BTreeSet::new();
        let staged = self.stage_write_with_dirty_dirs(config, &mut dirty)?;
        crate::fs_durability::sync_dir_set(dirty).map_err(slot_record_io)?;
        Ok(staged)
    }

    // formal: core — Stage a bounded receipt after applying the checked pending-entry disposition. | slot_receipt_rules::pending_slot_receipt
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
        if !slot_receipt_size(bytes.len() as u64) {
            return Err(invalid_slot_record());
        }
        let pending = match std::fs::symlink_metadata(&staged) {
            Ok(metadata) => Some((metadata.is_file(), metadata.nlink())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(slot_record_io(error)),
        };
        match pending_slot_receipt(pending) {
            PendingReceipt::RemoveThenCreate => {
                crate::fs_durability::remove_file(&staged).map_err(slot_record_io)?;
            }
            PendingReceipt::Create => {}
            PendingReceipt::Refuse => return Err(invalid_slot_record()),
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

    // formal: core — Format the stage path after checking the stored attempt. | slot_receipt_rules::slot_stage_attempt
    pub(in crate::supervisor) fn worktree_stage(&self, home: &Path) -> Result<PathBuf> {
        let stage = worktree_stage(home, self.worktree_operation()?)?;
        Ok(match slot_stage_attempt(self.worktree_stage_attempt) {
            None => stage,
            Some(attempt) => stage.with_extension(attempt.to_string()),
        })
    }
}

// formal: no decision — Encode an optional lineage section and its presence tag.
fn append_lineage_section<'a, const N: usize>(
    fields: &mut Vec<SlotLineageField<'a>>,
    section: Option<[SlotLineageField<'a>; N]>,
) {
    match section {
        Some(section) => fields.extend(section),
        None => fields.push(SlotLineageField::Absent),
    }
}

pub(in crate::supervisor) struct StagedSlotRecord {
    pub(in crate::supervisor) staged: PathBuf,
    pub(in crate::supervisor) record: PathBuf,
    pub(in crate::supervisor) file: std::fs::File,
}

impl StagedSlotRecord {
    // formal: no decision — Persist the open staged record and rename it to its recorded destination.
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

// formal: no decision — Return the fixed slot identity error.
pub(in crate::supervisor) fn invalid_slot_record() -> RuntimeError {
    RuntimeError::rejected(
        "agent_slot_identity_changed",
        "slot artifacts do not match their recorded lineage",
    )
}

// formal: no decision — Attach the observed I/O error to the fixed unavailable code.
pub(in crate::supervisor) fn slot_record_io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("agent_slot_record_unavailable", error.to_string())
}

// formal: core — Admit the saved inode on the current Home and return only that observed directory. | slot_receipt_rules::slot_capture_identity_matches
pub(in crate::supervisor) fn owned_if_present(
    root: &Path,
    path: &Path,
    expected: Option<DirectoryIdentity>,
) -> Result<Option<OwnedPath>> {
    owned_if_present_with_capture(root, path, expected, OwnedPath::capture)
}

// formal: core — Admit the retained inode and verify the returned capture before supplying cleanup custody. | slot_receipt_rules::slot_capture_identity_matches
fn owned_if_present_with_capture(
    root: &Path,
    path: &Path,
    expected: Option<DirectoryIdentity>,
    capture: impl FnOnce(&Path, &Path) -> Result<OwnedPath>,
) -> Result<Option<OwnedPath>> {
    let observed = DirectoryIdentity::inspect(root, path)?;
    match owned_slot_path(
        expected.map(|identity| identity.inode),
        observed.map(|identity| identity.inode),
    ) {
        OwnedSlotPath::Capture => {
            let admitted = observed.ok_or_else(invalid_slot_record)?;
            let captured = capture(root, path)?;
            require_same_slot_capture(admitted, captured).map(Some)
        }
        OwnedSlotPath::Absent => Ok(None),
        OwnedSlotPath::Refuse => Err(invalid_slot_record()),
    }
}

// formal: core — Keep the captured custody only if both current identity fields match admission. | slot_receipt_rules::slot_capture_identity_matches
fn require_same_slot_capture(admitted: DirectoryIdentity, captured: OwnedPath) -> Result<OwnedPath> {
    if !slot_capture_identity_matches((admitted.device, admitted.inode), captured.identity()) {
        return Err(invalid_slot_record());
    }
    Ok(captured)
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
    if slot_branch_base(commit.as_bytes(), resources.base_commit.as_bytes())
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

#[cfg(test)]
#[test]
fn writer_lineage_checks_every_retained_slot_field() {
    let original = serde_json::json!({
        "slot": "slot",
        "workspace": "w",
        "worktree": {"workspace": "project", "name": "tree"},
        "operation": "op",
        "resources": {
            "agent_id": "slot",
            "worktree_path": "/home/project/.worktrees/tree",
            "branch": "slot-branch",
            "base_commit": "base",
            "home": "/home/.cma/agents/slot/home"
        },
        "home_identity": {"device": 1, "inode": 2},
        "home_plan_digest": "home-digest",
        "home_adoption": {
            "operation": "adopt",
            "replacement": {"device": 1, "inode": 3},
            "plan_digest": "adopt-digest",
            "populated": true,
            "stage_attempt": 1
        },
        "worktree_identity": {"device": 1, "inode": 4},
        "worktree_stage_attempt": 2,
        "worktree_conflict_cleanup": true,
        "checkout_refusal": {"authority_fence": 3, "detail": "refused"},
        "registration": ["/home/project/.git/worktrees/tree", {"device": 1, "inode": 5}],
        "conversation": "conversation",
        "writer": {"boot": "boot", "operation": "writer"}
    });
    let binding: SlotBinding = serde_json::from_value(original.clone()).unwrap();
    assert!(binding.same_writer_lineage(&binding));
    for (field, value) in [
        ("/slot", serde_json::json!("other")),
        ("/workspace", serde_json::json!("other")),
        ("/worktree/workspace", serde_json::json!("other")),
        ("/worktree/name", serde_json::json!("other")),
        ("/operation", serde_json::json!("other")),
        ("/resources/agent_id", serde_json::json!("other")),
        ("/resources/worktree_path", serde_json::json!("/other")),
        ("/resources/branch", serde_json::json!("other")),
        ("/resources/base_commit", serde_json::json!("other")),
        ("/resources/home", serde_json::json!("/other")),
        ("/home_identity/device", serde_json::json!(7)),
        ("/home_identity/inode", serde_json::json!(7)),
        ("/home_plan_digest", serde_json::json!("other")),
        ("/home_adoption/operation", serde_json::json!("other")),
        ("/home_adoption/replacement/device", serde_json::json!(7)),
        ("/home_adoption/replacement/inode", serde_json::json!(7)),
        ("/home_adoption/plan_digest", serde_json::json!("other")),
        ("/home_adoption/populated", serde_json::json!(false)),
        ("/home_adoption/stage_attempt", serde_json::json!(7)),
        ("/worktree_identity/device", serde_json::json!(7)),
        ("/worktree_identity/inode", serde_json::json!(7)),
        ("/worktree_stage_attempt", serde_json::json!(7)),
        ("/worktree_conflict_cleanup", serde_json::json!(false)),
        ("/checkout_refusal/authority_fence", serde_json::json!(7)),
        ("/checkout_refusal/detail", serde_json::json!("other")),
        ("/registration/0", serde_json::json!("/other")),
        ("/registration/1/device", serde_json::json!(7)),
        ("/registration/1/inode", serde_json::json!(7)),
        ("/conversation", serde_json::json!("other")),
        ("/writer/boot", serde_json::json!("other")),
        ("/writer/operation", serde_json::json!("other")),
        ("/resources", serde_json::Value::Null),
        ("/home_identity", serde_json::Value::Null),
        ("/home_plan_digest", serde_json::Value::Null),
        ("/home_adoption", serde_json::Value::Null),
        ("/worktree_identity", serde_json::Value::Null),
        ("/checkout_refusal", serde_json::Value::Null),
        ("/registration", serde_json::Value::Null),
        ("/conversation", serde_json::Value::Null),
        ("/writer", serde_json::Value::Null),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(field).unwrap() = value;
        let changed: SlotBinding = serde_json::from_value(changed).unwrap();
        assert!(!binding.same_writer_lineage(&changed), "{field}");
        assert!(!changed.same_writer_lineage(&binding), "{field}");
    }

    let mut equivalent = original;
    equivalent["registration"][0] =
        serde_json::json!("/home/project/./.git//worktrees/tree/");
    let equivalent: SlotBinding = serde_json::from_value(equivalent).unwrap();
    assert!(binding.same_writer_lineage(&equivalent));
}

#[cfg(test)]
#[test]
fn owned_slot_capture_requires_the_admitted_current_directory() {
    let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let path = home.join("slot/home");
    let other = home.join("other/home");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::create_dir_all(&other).unwrap();

    let admitted = DirectoryIdentity::inspect(&home, &path).unwrap().unwrap();
    let saved = DirectoryIdentity { device: admitted.device ^ 1, inode: admitted.inode };
    let owned = owned_if_present(&home, &path, Some(saved)).unwrap().unwrap();
    assert_eq!(owned.identity(), (admitted.device, admitted.inode));

    let held = home.join("old");
    let error = owned_if_present_with_capture(&home, &path, Some(saved), |root, requested| {
        std::fs::rename(requested, &held).unwrap();
        std::fs::rename(&other, requested).unwrap();
        let replaced = OwnedPath::capture(root, requested)?;
        assert_ne!(replaced.identity().1, admitted.inode);
        Ok(replaced)
    })
    .unwrap_err();
    assert_eq!(error.code, "agent_slot_identity_changed");
    assert!(path.is_dir());
    assert!(held.is_dir());

    let different_device = DirectoryIdentity { device: admitted.device ^ 1, ..admitted };
    assert_eq!(
        require_same_slot_capture(different_device, owned).unwrap_err().code,
        "agent_slot_identity_changed",
    );

    std::fs::remove_dir_all(home).unwrap();
}

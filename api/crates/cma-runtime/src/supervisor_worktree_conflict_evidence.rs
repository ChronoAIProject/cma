//! Durable, fenced absence evidence written before removing a worktree
//! conflict loser's SlotBinding.
use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::WorktreeTarget;
use serde::{Deserialize, Serialize};

use super::{interrupted_git_registration, registration_record};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::mutation_ledger::{ConflictCleanupFence, Fenced, MutationPermit};
use crate::supervisor::agent::receipts::{
    invalid_slot_record, slot_record_io, worktree_stage, DirectoryIdentity, SlotBinding,
};
use crate::supervisor::Supervisor;
use crate::workspace_removal_paths::{inspect_live, Presence};

const MAX_CONFLICT_EVIDENCE: u64 = 16 * 1024;
const EVIDENCE_FILE: &str = "worktree-conflict-cleanup.json";
const EVIDENCE_PENDING_FILE: &str = "worktree-conflict-cleanup.json.pending";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::supervisor) struct WorktreeConflictCleanupEvidence {
    pub(in crate::supervisor) slot_id: AgentSlot,
    pub(in crate::supervisor) workspace_id: String,
    pub(in crate::supervisor) workspace_name: String,
    pub(in crate::supervisor) worktree_name: String,
    pub(in crate::supervisor) workspace_path: PathBuf,
    pub(in crate::supervisor) slot_worktree_path: PathBuf,
    pub(in crate::supervisor) worktree_stage_path: PathBuf,
    pub(in crate::supervisor) worktree_stage_attempt: u32,
    pub(in crate::supervisor) branch: String,
    pub(in crate::supervisor) base_commit: Option<String>,
    pub(in crate::supervisor) registration: Option<(PathBuf, DirectoryIdentity)>,
    pub(in crate::supervisor) worktree_identity: Option<DirectoryIdentity>,
    pub(in crate::supervisor) operation: String,
    pub(in crate::supervisor) worktree_operation: String,
    pub(in crate::supervisor) fence: ConflictCleanupFence,
}

impl WorktreeConflictCleanupEvidence {
    pub(in crate::supervisor) fn from_binding(
        config: &RuntimeConfig,
        binding: &SlotBinding,
        fence: ConflictCleanupFence,
    ) -> Result<Self> {
        let worktree_operation = binding.worktree_operation()?.to_owned();
        let workspace_path = config.home.join(&binding.worktree.workspace);
        let slot_worktree_path = crate::worktree::expected_path(
            &config.home,
            &binding.worktree.workspace,
            &binding.worktree.name,
        );
        let worktree_stage_path = binding.worktree_stage(&config.home)?;
        let branch = crate::worktree::slot_branch(&binding.worktree.name, &worktree_operation);
        if let Some(resources) = &binding.resources {
            if resources.branch != branch
                || Path::new(&resources.worktree_path) != slot_worktree_path
            {
                return Err(invalid_slot_record());
            }
        }
        let evidence = Self {
            slot_id: binding.slot.clone(),
            workspace_id: binding.workspace.clone(),
            workspace_name: binding.worktree.workspace.clone(),
            worktree_name: binding.worktree.name.clone(),
            workspace_path,
            slot_worktree_path,
            worktree_stage_path,
            worktree_stage_attempt: binding.worktree_stage_attempt,
            branch,
            base_commit: binding
                .resources
                .as_ref()
                .map(|resources| resources.base_commit.clone()),
            registration: binding.registration.clone(),
            worktree_identity: binding.worktree_identity,
            operation: binding.operation.clone(),
            worktree_operation,
            fence,
        };
        evidence.validate_paths(config)?;
        Ok(evidence)
    }

    fn validate_paths(&self, config: &RuntimeConfig) -> Result<()> {
        crate::paths::safe_component(self.slot_id.as_str(), "agent slot")?;
        crate::paths::safe_component(&self.workspace_id, "workspace id")?;
        crate::paths::safe_component(&self.workspace_name, "workspace name")?;
        crate::paths::safe_component(&self.worktree_name, "worktree name")?;
        if !is_hex_operation(&self.operation) || !is_hex_operation(&self.worktree_operation) {
            return Err(invalid_slot_record());
        }
        let expected_workspace_path = config.home.join(&self.workspace_name);
        let expected_worktree_path =
            crate::worktree::expected_path(&config.home, &self.workspace_name, &self.worktree_name);
        let base_stage = worktree_stage(&config.home, &self.worktree_operation)?;
        let expected_stage_path = if self.worktree_stage_attempt == 0 {
            base_stage
        } else {
            base_stage.with_extension(self.worktree_stage_attempt.to_string())
        };
        let expected_branch =
            crate::worktree::slot_branch(&self.worktree_name, &self.worktree_operation);
        if self.workspace_path != expected_workspace_path
            || self.slot_worktree_path != expected_worktree_path
            || self.worktree_stage_path != expected_stage_path
            || self.branch != expected_branch
        {
            return Err(invalid_slot_record());
        }
        if let Some(commit) = &self.base_commit {
            if !is_hex_commit(commit) {
                return Err(invalid_slot_record());
            }
        }
        if let Some((registration, _)) = &self.registration {
            let admin_parent = expected_workspace_path.join(".git/worktrees");
            let name = registration
                .strip_prefix(&admin_parent)
                .ok()
                .filter(|relative| relative.components().count() == 1)
                .and_then(Path::to_str)
                .ok_or_else(invalid_slot_record)?;
            crate::paths::safe_component(name, "Git registration name")?;
        }
        Ok(())
    }

    pub(in crate::supervisor) fn read(
        config: &RuntimeConfig,
        slot: &AgentSlot,
    ) -> Result<Option<Self>> {
        let record = evidence_record(config, slot)?;
        let parent = record
            .parent()
            .expect("evidence record has a slot directory");
        if !crate::agent_home::existing_parents_are_directories(&config.home, parent)? {
            return Ok(None);
        }
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&record)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(slot_record_io(error)),
        };
        let metadata = file.metadata().map_err(slot_record_io)?;
        if !metadata.is_file() || metadata.nlink() != 1 || metadata.len() > MAX_CONFLICT_EVIDENCE {
            return Err(invalid_slot_record());
        }
        let evidence: Self = serde_json::from_reader(file.take(MAX_CONFLICT_EVIDENCE + 1))
            .map_err(|_| invalid_slot_record())?;
        if &evidence.slot_id != slot {
            return Err(invalid_slot_record());
        }
        evidence.validate_paths(config)?;
        Ok(Some(evidence))
    }

    pub(in crate::supervisor) fn write(&self, config: &RuntimeConfig) -> Result<()> {
        self.validate_paths(config)?;
        let record = evidence_record(config, &self.slot_id)?;
        let parent = record
            .parent()
            .expect("evidence record has a slot directory");
        crate::agent_home::ensure_parents(&config.home, parent)?;
        let staged = parent.join(EVIDENCE_PENDING_FILE);
        let bytes = serde_json::to_vec(self).map_err(|_| invalid_slot_record())?;
        if bytes.len() as u64 > MAX_CONFLICT_EVIDENCE {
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
            .custom_flags(libc::O_NOFOLLOW)
            .open(&staged)
            .map_err(slot_record_io)?;
        file.write_all(&bytes).map_err(slot_record_io)?;
        file.sync_all().map_err(slot_record_io)?;
        crate::fs_durability::rename(&staged, &record).map_err(slot_record_io)
    }

    pub(in crate::supervisor) fn remove_if_present(
        config: &RuntimeConfig,
        slot: &AgentSlot,
    ) -> Result<()> {
        let record = evidence_record(config, slot)?;
        let parent = record
            .parent()
            .expect("evidence record has a slot directory");
        if !crate::agent_home::existing_parents_are_directories(&config.home, parent)? {
            return Ok(());
        }
        match std::fs::symlink_metadata(&record) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
                crate::fs_durability::remove_file(&record).map_err(slot_record_io)
            }
            Ok(_) => Err(invalid_slot_record()),
            Err(error) => Err(slot_record_io(error)),
        }
    }

    fn matches_workspace_slot(
        &self,
        config: &RuntimeConfig,
        workspace_id: &str,
        workspace_name: &str,
        slot: &AgentSlot,
    ) -> Result<bool> {
        self.validate_paths(config)?;
        Ok(&self.slot_id == slot
            && self.workspace_id == workspace_id
            && self.workspace_name == workspace_name
            && self.workspace_path == config.home.join(workspace_name))
    }

    fn matches_slot_target(
        &self,
        config: &RuntimeConfig,
        workspace_id: &str,
        slot: &AgentSlot,
        target: &WorktreeTarget,
    ) -> Result<bool> {
        if !self.matches_workspace_slot(config, workspace_id, &target.workspace, slot)? {
            return Ok(false);
        }
        let expected_path =
            crate::worktree::expected_path(&config.home, &target.workspace, &target.name);
        Ok(self.worktree_name == target.name && self.slot_worktree_path == expected_path)
    }

    pub(in crate::supervisor) async fn verify_artifacts_absent(
        &self,
        config: &RuntimeConfig,
    ) -> Result<bool> {
        self.validate_paths(config)?;
        if SlotBinding::read(config, &self.slot_id)?.is_some()
            || DirectoryIdentity::inspect(&config.home, &config.agent_home(self.slot_id.as_str()))?
                .is_some()
            || DirectoryIdentity::inspect(&config.home, &self.worktree_stage_path)?.is_some()
        {
            return Ok(false);
        }
        if let Some(identity) = self.worktree_identity {
            if identity.matches_observed(DirectoryIdentity::inspect(
                &config.home,
                &self.slot_worktree_path,
            )?) {
                return Ok(false);
            }
        }
        if let Some((registration, registered)) = &self.registration {
            if registered.matches_observed(DirectoryIdentity::inspect(&config.home, registration)?)
            {
                return Ok(false);
            }
        }
        let target = WorktreeTarget {
            workspace: self.workspace_name.clone(),
            name: self.worktree_name.clone(),
        };
        if interrupted_git_registration(
            config,
            &target,
            &self.worktree_stage_path,
            &self.worktree_operation,
        )?
        .is_some()
        {
            return Ok(false);
        }
        if inspect_live(&config.home, &self.workspace_id, &self.workspace_name)?
            != Presence::Original
        {
            return Ok(true);
        }
        if has_locked_worktree_registration(&self.workspace_path, &self.worktree_operation)? {
            return Ok(false);
        }
        slot_branch_absent(config, &self.workspace_path, &self.branch).await
    }
}

pub(super) fn has_locked_worktree_registration(repository: &Path, operation: &str) -> Result<bool> {
    if !crate::worktree::repository_exists(repository)? {
        return Ok(false);
    }
    let parent = repository.join(".git/worktrees");
    if !crate::worktree::real_directory_or_absent(&parent)? {
        return Ok(false);
    }
    for entry in std::fs::read_dir(&parent).map_err(slot_record_io)? {
        let entry = entry.map_err(slot_record_io)?;
        if !entry.file_type().map_err(slot_record_io)?.is_dir() {
            continue;
        }
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(entry.path())
            .map_err(slot_record_io)?;
        if registration_record(&directory, "locked")?
            .is_some_and(|reason| reason.trim_end() == operation)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) async fn slot_branch_absent(
    config: &RuntimeConfig,
    repository: &Path,
    branch: &str,
) -> Result<bool> {
    if !crate::worktree::repository_exists(repository)? {
        return Ok(true);
    }
    let reference = format!("refs/heads/{branch}");
    let git = crate::git::GitRunner::new(config.allow_local_git);
    let observed = git
        .checked(
            repository,
            ["for-each-ref", "--format=%(refname)", reference.as_str()],
            "verify isolated slot branch absent",
        )
        .await?;
    Ok(!observed.stdout.lines().any(|line| line == reference))
}

pub(in crate::supervisor) fn collect_unbound_conflict_evidence(
    config: &RuntimeConfig,
) -> Result<Vec<(AgentSlot, WorktreeConflictCleanupEvidence)>> {
    let root = config.home.join(".cma/agents");
    if !crate::agent_home::existing_parents_are_directories(&config.home, &root)? {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&root).map_err(slot_record_io)? {
        let entry = entry.map_err(slot_record_io)?;
        if !entry.file_type().map_err(slot_record_io)?.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let slot = AgentSlot::new(name);
        if SlotBinding::read(config, &slot).is_ok_and(|binding| binding.is_some()) {
            continue;
        }
        if let Ok(Some(evidence)) = WorktreeConflictCleanupEvidence::read(config, &slot) {
            found.push((slot, evidence));
        }
    }
    Ok(found)
}

pub(in crate::supervisor) fn prune_workspace_conflict_cleanup_evidence(
    config: &RuntimeConfig,
    workspace_id: &str,
    workspace_name: &str,
) -> Result<()> {
    for (slot, evidence) in collect_unbound_conflict_evidence(config)? {
        if evidence.workspace_id == workspace_id || evidence.workspace_name == workspace_name {
            WorktreeConflictCleanupEvidence::remove_if_present(config, &slot)?;
        }
    }
    Ok(())
}

impl Supervisor {
    pub(in crate::supervisor) async fn workspace_slot_conflict_cleaned(
        &self,
        permit: &MutationPermit,
        workspace_id: &str,
        workspace_name: &str,
        slot: &AgentSlot,
    ) -> Fenced<bool> {
        let _worktree = self.worktree_gate.lock().await;
        let evidence = match WorktreeConflictCleanupEvidence::read(&self.config, slot) {
            Ok(Some(evidence)) => evidence,
            Ok(None) => return Ok(Ok(false)),
            Err(error) if error.code == "agent_slot_identity_changed" => return Ok(Ok(false)),
            Err(error) => return Err(error),
        };
        if !evidence.matches_workspace_slot(&self.config, workspace_id, workspace_name, slot)?
            || !evidence.verify_artifacts_absent(&self.config).await?
        {
            return Ok(Ok(false));
        }
        self.mutations
            .mutation_ledger()?
            .workspace_slot_conflict_absent(
                permit,
                workspace_id,
                slot.as_str(),
                &evidence.operation,
                evidence.fence,
            )
            .await
    }

    pub(in crate::supervisor) async fn verify_purge_conflict_cleanup_absence(
        &self,
        permit: &MutationPermit,
        workspace_id: &str,
        slot: &AgentSlot,
        purge_operation: &str,
        target: &WorktreeTarget,
    ) -> Fenced<bool> {
        let _worktree = self.worktree_gate.lock().await;
        let Some(evidence) = WorktreeConflictCleanupEvidence::read(&self.config, slot)? else {
            return Ok(Ok(false));
        };
        if !evidence.matches_slot_target(&self.config, workspace_id, slot, target)?
            || !evidence.verify_artifacts_absent(&self.config).await?
        {
            return Ok(Ok(false));
        }
        self.mutations
            .mutation_ledger()?
            .slot_purge_conflict_absent(
                permit,
                workspace_id,
                slot.as_str(),
                purge_operation,
                &evidence.operation,
                evidence.fence,
            )
            .await
    }

    pub(in crate::supervisor) async fn prune_superseded_conflict_cleanup_evidence(
        &self,
    ) -> Result<()> {
        let candidates = collect_unbound_conflict_evidence(&self.config)?;
        if candidates.is_empty() {
            return Ok(());
        }
        let Ok(ledger) = self.mutations.mutation_ledger() else {
            return Ok(());
        };
        let _writer = self.removal_writer_guard()?;
        let _worktree = self.worktree_gate.lock().await;
        for (slot, evidence) in candidates {
            if ledger
                .conflict_cleanup_evidence_superseded(evidence.workspace_id, evidence.fence)
                .await?
                && SlotBinding::read(&self.config, &slot)?.is_none()
            {
                WorktreeConflictCleanupEvidence::remove_if_present(&self.config, &slot)?;
            }
        }
        Ok(())
    }
}

fn evidence_record(config: &RuntimeConfig, slot: &AgentSlot) -> Result<PathBuf> {
    crate::paths::safe_component(slot.as_str(), "agent slot")?;
    let home = config.agent_home(slot.as_str());
    Ok(home
        .parent()
        .expect("agent home has a slot directory")
        .join(EVIDENCE_FILE))
}

fn is_hex_operation(value: &str) -> bool {
    value.len() == 64 && is_lowercase_hex(value)
}

fn is_hex_commit(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && is_lowercase_hex(value)
}

fn is_lowercase_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

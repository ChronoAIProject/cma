use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use layer3_adapter::wire::v4::{
    AgentFault, AgentReopenOutcome, ReopenAgent, Reopened, RestoreAndReopenBatchPayload,
    RestoreAndReopenBatchReceipt, RetainedDirectoryTombstone,
};
use layer3_adapter::AgentSlot;

use super::agent::receipts::{invalid_slot_record, SlotBinding, SlotWriter};
use super::agent_process::SlotSpawnMode;
use super::agent_recovery::matches_retained_plan;
use super::workspace_reconciliation::verified_writer_worktree;
use super::Supervisor;
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit};
use crate::paths::{safe_component, safe_relative};
use crate::workspace_removal_paths::{inspect_live, Presence};
use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath};

impl Supervisor {
    pub(crate) async fn restore_and_reopen_batch_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: RestoreAndReopenBatchPayload,
    ) -> Fenced<RestoreAndReopenBatchReceipt> {
        let binding = self.require_bootstrap_binding()?;
        let installation = crate::install_state::inspect(&self.config)?;
        if !binding.installation_ready(installation.as_ref())? {
            return Err(RuntimeError::rejected(
                "retained_installation_unconfirmed",
                "retained reopen requires the original completed installation",
            ));
        }
        let RestoreAndReopenBatchPayload {
            rt_op_id,
            credential,
            pending_dir_tombstones,
            agents,
        } = request;
        validate_agents(&self.config, &agents)?;
        let frame = self
            .validate_bootstrap_credential(&rt_op_id, credential)
            .await?;
        let mut prior_faults = match self.clear_prior_batch_slot_writers(permit, &agents).await? {
            Ok(faults) => faults,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if !pending_dir_tombstones.is_empty() {
            let live = self.agents.read().await;
            let protected_paths = agents
                .iter()
                .flat_map(|agent| [&agent.cwd, &agent.home])
                .chain(
                    live.values()
                        .flat_map(|process| [&process.launch.cwd, &process.launch.home]),
                )
                .map(PathBuf::from)
                .collect::<Vec<_>>();
            drop(live);
            let config = self.config.clone();
            let operation = rt_op_id.clone();
            let ledger = self.mutations.mutation_ledger()?;
            if let Err(refusal) = ledger
                .publish_mutation(permit, move || {
                    apply_tombstones(
                        &config,
                        &operation,
                        &pending_dir_tombstones,
                        &protected_paths,
                    )
                })
                .await?
            {
                return Ok(Err(refusal));
            }
        }
        self.activate_bootstrap_credential(&frame).await?;
        let preclaimed = match self
            .claim_batch_slot_writers(permit, &rt_op_id, &agents, &prior_faults)
            .await?
        {
            Ok(claimed) => claimed,
            Err(refusal) => return Ok(Err(refusal)),
        };

        let outcomes = futures_util::future::join_all(agents.into_iter().map(|agent| {
            let fault = prior_faults.remove(&agent.agent_id);
            let spawn_mode = if preclaimed.contains(&agent.agent_id) {
                SlotSpawnMode::PreclaimedWriter
            } else {
                SlotSpawnMode::ClaimWriter
            };
            self.reopen_batch_slot(permit, &rt_op_id, agent, fault, spawn_mode)
        }))
        .await;
        let mut agents = Vec::with_capacity(outcomes.len());
        // All in-flight slots settle before deciding the batch outcome, so a
        // retry can recover exact per-slot evidence in the same order.
        for outcome in outcomes {
            match outcome? {
                Ok(Ok(reopened)) => agents.push(AgentReopenOutcome::Reopened(reopened)),
                Ok(Err(fault)) => agents.push(AgentReopenOutcome::AgentFault(fault)),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        Ok(Ok(RestoreAndReopenBatchReceipt { rt_op_id, agents }))
    }

    async fn claim_batch_slot_writers(
        &self,
        permit: &MutationPermit,
        operation: &str,
        agents: &[ReopenAgent],
        prior_faults: &BTreeMap<AgentSlot, RuntimeError>,
    ) -> Fenced<HashSet<AgentSlot>> {
        if agents.len() <= 1 {
            return Ok(Ok(HashSet::new()));
        }
        let _worktree = self.worktree_gate.lock().await;
        let _spawn = self.spawn_slot_gate.lock().await;
        let live = self.agents.read().await;
        let mut claimed_slots = live.len();
        let mut claimed_cwds: HashSet<String> = live
            .values()
            .map(|process| process.launch.cwd.clone())
            .collect();
        let mut candidates = Vec::with_capacity(agents.len());
        for agent in agents {
            if prior_faults.contains_key(&agent.agent_id)
                || live.contains_key(&agent.agent_id)
                || claimed_slots >= super::MAX_AGENT_SLOTS
                || claimed_cwds.contains(&agent.cwd)
            {
                continue;
            }
            let Ok(Some(binding)) = SlotBinding::read(&self.config, &agent.agent_id) else {
                continue;
            };
            if binding.writer.is_some()
                || !matches_retained_plan(&self.config, &binding, agent)
                || !Path::new(&agent.cwd).join(".git").is_file()
                || crate::conversation::verify_named(
                    Path::new(&agent.home),
                    &agent.conversation_id.0,
                )
                .is_err()
                || self.validate_slot_launch_plan(&agent.launch).is_err()
            {
                continue;
            }
            claimed_slots += 1;
            claimed_cwds.insert(agent.cwd.clone());
            candidates.push(binding);
        }
        drop(live);
        if candidates.len() <= 1 {
            return Ok(Ok(HashSet::new()));
        }
        let writer = SlotWriter {
            boot: self.boot_id.clone(),
            operation: operation.to_owned(),
        };
        let config = self.config.clone();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut to_write = Vec::with_capacity(candidates.len());
                for previous in candidates {
                    if let Ok(Some(mut current)) = SlotBinding::read(&config, &previous.slot) {
                        if current.same_writer_lineage(&previous) {
                            current.writer = Some(writer.clone());
                            to_write.push(current);
                        }
                    }
                }
                let mut batch_faults = BTreeMap::new();
                Ok(write_slot_bindings_batch(
                    &config,
                    to_write,
                    &mut batch_faults,
                ))
            })
            .await
    }

    async fn reopen_batch_slot(
        &self,
        permit: &MutationPermit,
        operation: &str,
        agent: ReopenAgent,
        prior_fault: Option<RuntimeError>,
        spawn_mode: SlotSpawnMode,
    ) -> Fenced<std::result::Result<Reopened, AgentFault>> {
        let agent_id = agent.agent_id.clone();
        let conversation_id = agent.conversation_id.clone();
        let prior_failed = prior_fault.is_some();
        let result = match prior_fault {
            Some(error) => Err(error),
            None => self.reopen_slot(permit, operation, agent, spawn_mode).await,
        };
        match result {
            Ok(Ok(reopened))
                if reopened.agent_id == agent_id && reopened.conversation_id == conversation_id =>
            {
                Ok(Ok(Ok(reopened)))
            }
            Ok(Ok(_)) => Err(RuntimeError::unavailable(
                "retained_reopen_receipt_mismatch",
                "reopened slot did not prove the original conversation",
            )),
            Ok(Err(refusal)) => Ok(Err(refusal)),
            // The slot owner returns a terminal failure only after proving
            // the failed attempt left no process. For an uncertain cleanup
            // the parent operation must remain recoverable.
            Err(error) if prior_failed || !error.retryable => {
                tracing::warn!(
                    operation,
                    slot = agent_id.as_str(),
                    code = error.code,
                    "retained slot did not reopen"
                );
                Ok(Ok(Err(AgentFault {
                    agent_id,
                    code: error.code,
                    detail: "the retained conversation could not be reopened".into(),
                })))
            }
            Err(error) => Err(error),
        }
    }
}

pub(in crate::supervisor) fn write_slot_bindings_batch(
    config: &RuntimeConfig,
    bindings: Vec<SlotBinding>,
    faults: &mut BTreeMap<AgentSlot, RuntimeError>,
) -> HashSet<AgentSlot> {
    let mut staged = Vec::with_capacity(bindings.len());
    let mut dirty = BTreeSet::new();
    for binding in bindings {
        match binding.stage_write_with_dirty_dirs(config, &mut dirty) {
            Ok(record) => staged.push((binding.slot, record)),
            Err(_) => {
                faults.insert(binding.slot, invalid_slot_record());
            }
        }
    }
    if staged.is_empty() {
        return HashSet::new();
    }
    let (mut entries, files): (Vec<_>, Vec<_>) = staged
        .into_iter()
        .map(|(slot, record)| ((slot, record.staged, record.record), record.file))
        .unzip();
    let dirs: Vec<PathBuf> = dirty.into_iter().collect();
    if crate::fs_durability::sync_files_and_dirs(&files, &dirs).is_err() {
        let dirs_ok = crate::fs_durability::sync_dir_set(dirs.into_iter().collect()).is_ok();
        let mut synced = Vec::with_capacity(entries.len());
        for (entry, file) in entries.into_iter().zip(files) {
            if dirs_ok && file.sync_all().is_ok() {
                synced.push(entry);
            } else {
                faults.insert(entry.0, invalid_slot_record());
            }
        }
        entries = synced;
    } else {
        drop(files);
    }
    let mut renamed = Vec::with_capacity(entries.len());
    let mut parents = BTreeSet::new();
    for (slot, staged_path, record_path) in entries {
        if std::fs::rename(&staged_path, &record_path).is_ok() {
            let parent = record_path
                .parent()
                .expect("slot record has an agent directory")
                .to_path_buf();
            parents.insert(parent.clone());
            renamed.push((slot, parent));
        } else {
            faults.insert(slot, invalid_slot_record());
        }
    }
    let mut written = HashSet::with_capacity(renamed.len());
    if crate::fs_durability::sync_dir_set(parents).is_ok() {
        written.extend(renamed.into_iter().map(|(slot, _)| slot));
    } else {
        for (slot, parent) in renamed {
            if crate::fs_durability::sync_directory(&parent).is_ok() {
                written.insert(slot);
            } else {
                faults.insert(slot, invalid_slot_record());
            }
        }
    }
    written
}

fn validate_agents(config: &RuntimeConfig, agents: &[ReopenAgent]) -> Result<()> {
    let mut slots = HashSet::new();
    if agents.len() > super::MAX_AGENT_SLOTS {
        return Err(invalid_batch(
            "retained batch exceeds the runtime slot limit",
        ));
    }
    for agent in agents {
        let slot = agent.agent_id.as_str();
        safe_component(slot, "retained agent slot")?;
        if !slots.insert(slot)
            || agent.conversation_id.0.is_empty()
            || Path::new(&agent.home) != config.agent_home(slot)
            || crate::worktree::parse_path(&config.home, Path::new(&agent.cwd)).is_none()
        {
            return Err(invalid_batch(
                "invalid or duplicated retained agent identity",
            ));
        }
    }
    Ok(())
}

fn apply_tombstones(
    config: &RuntimeConfig,
    operation: &str,
    tombstones: &[RetainedDirectoryTombstone],
    protected_paths: &[PathBuf],
) -> Result<()> {
    crate::persistent_home::verify(config)?;
    let mut owned = Vec::with_capacity(tombstones.len());
    let mut selected = HashSet::new();
    for tombstone in tombstones {
        if Some(tombstone.home_identity.as_str()) != config.home_identity.as_deref() {
            return Err(invalid_batch("tombstone names another retained home"));
        }
        safe_component(&tombstone.incarnation_id, "directory incarnation")?;
        let path = Path::new(&tombstone.path);
        let relative = path
            .strip_prefix(&config.home)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| invalid_batch("tombstone is outside the retained home"))?;
        let relative = safe_relative(relative, "retained directory tombstone")?;
        let components = relative
            .iter()
            .map(|component| component.to_str().expect("validated UTF-8"))
            .collect::<Vec<_>>();
        let present = directory_present(&config.home, &relative)?;
        let original = match components.as_slice() {
            [workspace] if !workspace.starts_with('.') => {
                present
                    && inspect_live(&config.home, &tombstone.incarnation_id, workspace)?
                        == Presence::Original
            }
            [".cma", "agents", slot, "home"] if *slot == tombstone.incarnation_id => present,
            [workspace, ".worktrees", name] => {
                safe_component(workspace, "workspace")?;
                safe_component(name, "worktree")?;
                let incarnation = &tombstone.incarnation_id;
                if present
                    && (incarnation.len() != 64
                        || !incarnation
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
                {
                    return Err(invalid_batch(
                        "worktree tombstone lacks its materialization key",
                    ));
                }
                present
                    && crate::worktree::matches_retained_incarnation(
                        &config.home,
                        workspace,
                        name,
                        &tombstone.incarnation_id,
                    )?
            }
            _ => return Err(invalid_batch("tombstone is not a managed directory")),
        };
        if original {
            if protected_paths
                .iter()
                .any(|protected| protected.starts_with(path))
            {
                return Err(invalid_batch("tombstone overlaps a retained or live slot"));
            }
            if selected.insert(path) {
                owned.push((tombstone, OwnedPath::capture(&config.home, path)?));
            }
        }
    }
    require_tombstone_writers_stopped(config, &owned)?;
    // Child entries must move while their validated parent paths still exist.
    owned.sort_by_key(|(tombstone, _)| {
        std::cmp::Reverse(Path::new(&tombstone.path).components().count())
    });
    for (_, target) in owned {
        atomic_move_to_trash(&config.home, &target, operation)?;
    }
    if !tombstones.is_empty() && directory_present(&config.home, Path::new(".trash"))? {
        crate::fs_durability::sync_directory(&config.home.join(".trash")).map_err(tombstone_io)?;
    }
    tracing::info!(
        operation,
        tombstones = tombstones.len(),
        "retained directory tombstones settled"
    );
    Ok(())
}

fn require_tombstone_writers_stopped(
    config: &RuntimeConfig,
    targets: &[(&RetainedDirectoryTombstone, OwnedPath)],
) -> Result<()> {
    if targets.is_empty() {
        return Ok(());
    }
    let root = config.home.join(".cma/agents");
    if !crate::agent_home::existing_parents_are_directories(&config.home, &root)? {
        return Ok(());
    }
    for entry in std::fs::read_dir(root).map_err(tombstone_io)? {
        let entry = entry.map_err(tombstone_io)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| invalid_batch("invalid slot directory name"))?;
        if !entry.file_type().map_err(tombstone_io)?.is_dir() {
            return Err(invalid_batch("slot inventory contains a non-directory"));
        }
        let slot = AgentSlot::new(name);
        let Some(binding) = SlotBinding::read(config, &slot)? else {
            continue;
        };
        let Some(worktree) = verified_writer_worktree(config, &binding)? else {
            continue;
        };
        let home = config.agent_home(slot.as_str());
        if targets.iter().any(|(tombstone, _)| {
            let path = Path::new(&tombstone.path);
            worktree.starts_with(path)
                || home.starts_with(path)
                || (path.parent() == Some(config.home.as_path())
                    && tombstone.incarnation_id == binding.workspace)
        }) {
            return Err(RuntimeError::unavailable(
                "retained_tombstone_writer_unconfirmed",
                "retained directory removal requires confirmed slot writer finality",
            ));
        }
    }
    Ok(())
}

fn directory_present(root: &Path, relative: &Path) -> Result<bool> {
    let mut path = root.to_path_buf();
    for component in relative {
        path.push(component);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(invalid_batch("tombstone traverses a non-directory")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // A previous attempt may have lost its reply after rename.
                crate::fs_durability::sync_parent(&path).map_err(tombstone_io)?;
                return Ok(false);
            }
            Err(error) => return Err(tombstone_io(error)),
        }
    }
    Ok(true)
}

fn tombstone_io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "retained_tombstone_unavailable",
        format!("retained directory I/O: {error}"),
    )
}

fn invalid_batch(detail: &'static str) -> RuntimeError {
    RuntimeError::rejected("retained_batch_invalid", detail)
}

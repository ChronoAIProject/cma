use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{CredentialPlan, ReopenAgent};

use super::super::agent::receipts::{invalid_slot_record, SlotBinding, SlotWriter};
use super::super::agent::slot_v4::finality;
use super::super::agent_recovery::matches_retained_plan;
use super::super::Supervisor;
use crate::config::RuntimeConfig;
use crate::failure::RuntimeError;
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};

pub(super) type BatchSlotWriters = (BTreeMap<AgentSlot, RuntimeError>, HashSet<AgentSlot>);

impl Supervisor {
    /// When no directory tombstones need to be settled first, merge prior-boot
    /// writer clearing and current-boot writer claiming into a single ledger
    /// publication and a single `slot.json` batch write.
    pub(super) async fn clear_and_claim_batch_slot_writers(
        &self,
        permit: &MutationPermit,
        operation: &str,
        frame: &(String, CredentialPlan),
        agents: &[ReopenAgent],
    ) -> Fenced<BatchSlotWriters> {
        if !matches!(permit.scope(), MutationScope::Sandbox) {
            return Err(invalid_slot_record());
        }
        let mut faults = BTreeMap::new();
        let mut valid = Vec::with_capacity(agents.len());
        let mut has_prior_writers = false;
        for agent in agents {
            match SlotBinding::read(&self.config, &agent.agent_id) {
                Ok(Some(binding)) if matches_retained_plan(&self.config, &binding, agent) => {
                    let prior_writer = binding
                        .writer
                        .as_ref()
                        .is_some_and(|writer| writer.boot != self.boot_id);
                    has_prior_writers |= prior_writer;
                    valid.push((agent, binding, prior_writer));
                }
                _ => {
                    faults.insert(agent.agent_id.clone(), invalid_slot_record());
                }
            }
        }
        if has_prior_writers && !self.writer_boundary.began_pid_namespace() {
            self.writer_boundary
                .require_no_writers_with_desktop(self.desktop_process.as_ref())
                .map_err(finality)?;
        }
        self.activate_bootstrap_credential(frame).await?;
        let _worktree = self.worktree_gate.lock().await;
        let _spawn = self.spawn_slot_gate.lock().await;
        let live = self.agents.read().await;
        let dormant = self.dormant_slots.read().await;
        let mut claimed_slots = live.len()
            + dormant
                .values()
                .filter(|slot| slot.rt_op_id != operation)
                .count();
        let mut claimed_cwds: HashSet<String> = live
            .values()
            .map(|process| process.launch.cwd.clone())
            .chain(
                dormant
                    .values()
                    .filter(|slot| slot.rt_op_id != operation)
                    .map(|slot| slot.resources.worktree_path.clone()),
            )
            .collect();
        let mut updates = Vec::with_capacity(valid.len());
        let mut already_claimed = HashSet::new();
        for (agent, binding, prior_writer) in valid {
            let dormant_conflict = dormant
                .get(&agent.agent_id)
                .is_some_and(|slot| slot.rt_op_id != operation);
            let same_op_writer = binding
                .writer
                .as_ref()
                .is_some_and(|writer| writer.boot == self.boot_id && writer.operation == operation);
            let can_claim = !live.contains_key(&agent.agent_id)
                && !dormant_conflict
                && claimed_slots < super::super::MAX_AGENT_SLOTS
                && !claimed_cwds.contains(&agent.cwd)
                && (binding.writer.is_none() || prior_writer || same_op_writer)
                && Path::new(&agent.cwd).join(".git").is_file()
                && crate::conversation::verify_named(
                    Path::new(&agent.home),
                    &agent.conversation_id.0,
                )
                .is_ok()
                && self.validate_slot_launch_plan(&agent.launch).is_ok();
            if can_claim {
                claimed_slots += 1;
                claimed_cwds.insert(agent.cwd.clone());
                if same_op_writer {
                    already_claimed.insert(agent.agent_id.clone());
                } else {
                    updates.push((binding, true, prior_writer));
                }
            } else if prior_writer {
                updates.push((binding, false, true));
            }
        }
        drop(dormant);
        drop(live);
        if updates.is_empty() {
            return Ok(Ok((faults, already_claimed)));
        }
        let writer = SlotWriter {
            boot: self.boot_id.clone(),
            operation: operation.to_owned(),
        };
        let config = self.config.clone();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut to_write = Vec::with_capacity(updates.len());
                let mut claim_slots = HashSet::with_capacity(updates.len());
                let mut prior_slots = HashSet::with_capacity(updates.len());
                for (previous, claim, prior_writer) in updates {
                    if prior_writer {
                        prior_slots.insert(previous.slot.clone());
                    }
                    match SlotBinding::read(&config, &previous.slot) {
                        Ok(Some(mut current)) if current.same_writer_lineage(&previous) => {
                            if claim {
                                current.writer = Some(writer.clone());
                                claim_slots.insert(current.slot.clone());
                            } else {
                                current.writer = None;
                            }
                            to_write.push(current);
                        }
                        _ if prior_writer => {
                            faults.insert(previous.slot, invalid_slot_record());
                        }
                        _ => {}
                    }
                }
                let mut batch_faults = BTreeMap::new();
                let written = write_slot_bindings_batch(&config, to_write, &mut batch_faults);
                for (slot, error) in batch_faults {
                    if prior_slots.contains(&slot) {
                        faults.insert(slot, error);
                    }
                }
                let mut claimed: HashSet<AgentSlot> = claim_slots
                    .into_iter()
                    .filter(|slot| written.contains(slot))
                    .collect();
                claimed.extend(already_claimed);
                Ok((faults, claimed))
            })
            .await
    }

    pub(super) async fn claim_batch_slot_writers(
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
        let dormant = self.dormant_slots.read().await;
        let mut claimed_slots = live.len()
            + dormant
                .values()
                .filter(|slot| slot.rt_op_id != operation)
                .count();
        let mut claimed_cwds: HashSet<String> = live
            .values()
            .map(|process| process.launch.cwd.clone())
            .chain(
                dormant
                    .values()
                    .filter(|slot| slot.rt_op_id != operation)
                    .map(|slot| slot.resources.worktree_path.clone()),
            )
            .collect();
        let mut candidates = Vec::with_capacity(agents.len());
        for agent in agents {
            let dormant_conflict = dormant
                .get(&agent.agent_id)
                .is_some_and(|slot| slot.rt_op_id != operation);
            if prior_faults.contains_key(&agent.agent_id)
                || live.contains_key(&agent.agent_id)
                || dormant_conflict
                || claimed_slots >= super::super::MAX_AGENT_SLOTS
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
        drop(dormant);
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

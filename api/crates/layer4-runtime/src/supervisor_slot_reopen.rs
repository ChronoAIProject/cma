use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use cma_runtime_wire::wire::v4::{ReopenAgent, Reopened};

use super::super::receipts::SlotWriter;
use super::*;
use crate::supervisor::dormant_slot::DormantReopenSlot;
use crate::supervisor::MAX_AGENT_SLOTS;
use crate::workspace_removal_paths::{self, Presence};

struct ConfirmedBatchReopen {
    pub agent_id: AgentSlot,
    pub process: Arc<SlotProcess>,
    pub conversation_id: ConversationId,
    pub started: Instant,
    pub prepare_ms: u64,
    pub spawn_ms: u64,
    pub verify_startup_ms: u64,
}

pub(in crate::supervisor) struct ConfirmedDormantBatchReopen {
    pub dormant: Arc<DormantReopenSlot>,
    pub writer_claimed: bool,
    pub started: Instant,
    pub prepare_ms: u64,
}

pub(in crate::supervisor) struct PublishedBatchReopen {
    pub index: usize,
    pub agent_id: AgentSlot,
    pub outcome: std::result::Result<Reopened, RuntimeError>,
}

impl Supervisor {
    pub(crate) async fn reopen_slot(
        &self,
        permit: &MutationPermit,
        operation: &str,
        plan: ReopenAgent,
        spawn_mode: SlotSpawnMode,
    ) -> Fenced<Reopened> {
        let confirmed = match self
            .reopen_slot_unpub(permit, operation, plan, spawn_mode)
            .await?
        {
            Ok(confirmed) => confirmed,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let (conversation_id, spawn_ms, verify_startup_ms) = match self
            .publish_confirmed_conversation(
                permit,
                confirmed.process,
                confirmed.conversation_id,
                confirmed.spawn_ms,
                confirmed.verify_startup_ms,
            )
            .await?
        {
            Ok(published) => published,
            Err(refusal) => return Ok(Err(refusal)),
        };
        tracing::info!(
            event = "agent_slot_operation",
            action = "reopen",
            boot = self.boot_id,
            slot = confirmed.agent_id.as_str(),
            rt_op_id = operation,
            prepare_ms = confirmed.prepare_ms,
            spawn_ms,
            verify_startup_ms,
            total_ms = elapsed_ms(confirmed.started),
        );
        Ok(Ok(Reopened {
            agent_id: confirmed.agent_id,
            conversation_id,
        }))
    }

    async fn reopen_slot_unpub(
        &self,
        permit: &MutationPermit,
        operation: &str,
        plan: ReopenAgent,
        spawn_mode: SlotSpawnMode,
    ) -> Fenced<ConfirmedBatchReopen> {
        let started = Instant::now();
        let agent = plan.agent_id.clone();
        let binding = SlotBinding::read(&self.config, &agent)?.ok_or_else(invalid_slot_record)?;
        if !matches!(permit.scope(), MutationScope::Sandbox) {
            binding.require_workspace(slot_workspace(permit, &agent)?)?;
        }
        let resources = binding.resources.as_ref().ok_or_else(invalid_slot_record)?;
        if resources.worktree_path != plan.cwd
            || resources.home != plan.home
            || binding.conversation.as_ref() != Some(&plan.conversation_id)
            || binding.home_adoption.is_some()
            || workspace_removal_paths::inspect_live(
                &self.config.home,
                &binding.workspace,
                &binding.worktree.workspace,
            )? != Presence::Original
        {
            return Err(invalid_slot_record());
        }
        let (home_id, worktree_id) = (
            binding.home_identity.ok_or_else(invalid_slot_record)?,
            binding.worktree_identity.ok_or_else(invalid_slot_record)?,
        );
        home_id.require(&self.config.home, Path::new(&plan.home))?;
        worktree_id.require(&self.config.home, Path::new(&plan.cwd))?;
        if !matches!(spawn_mode, SlotSpawnMode::PreclaimedWriter) {
            crate::conversation::verify_named(Path::new(&plan.home), &plan.conversation_id.0)?;
        }
        let prepare_ms = elapsed_ms(started);
        let (process, conversation_id, spawn_ms, verify_startup_ms) = match self
            .spawn_and_confirm_slot_process(
                permit,
                operation,
                resources,
                plan.launch,
                Some(&plan.conversation_id),
                spawn_mode,
            )
            .await?
        {
            Ok(confirmed) => confirmed,
            Err(refusal) => return Ok(Err(refusal)),
        };
        Ok(Ok(ConfirmedBatchReopen {
            agent_id: agent,
            process,
            conversation_id,
            started,
            prepare_ms,
            spawn_ms,
            verify_startup_ms,
        }))
    }

    pub(in crate::supervisor) async fn prepare_dormant_batch_slot(
        &self,
        permit: &MutationPermit,
        operation: &str,
        plan: ReopenAgent,
        spawn_mode: SlotSpawnMode,
    ) -> Fenced<ConfirmedDormantBatchReopen> {
        let started = Instant::now();
        let preclaimed = matches!(spawn_mode, SlotSpawnMode::PreclaimedWriter);
        let agent = plan.agent_id.clone();
        let binding = SlotBinding::read(&self.config, &agent)?.ok_or_else(invalid_slot_record)?;
        let validated: Result<(PreparedAgentResources, bool)> = async {
            if !matches!(permit.scope(), MutationScope::Sandbox) {
                binding.require_workspace(slot_workspace(permit, &agent)?)?;
            }
            let resources = binding.resources.clone().ok_or_else(invalid_slot_record)?;
            if resources.worktree_path != plan.cwd
                || resources.home != plan.home
                || binding.conversation.as_ref() != Some(&plan.conversation_id)
                || binding.home_adoption.is_some()
                || workspace_removal_paths::inspect_live(
                    &self.config.home,
                    &binding.workspace,
                    &binding.worktree.workspace,
                )? != Presence::Original
            {
                return Err(invalid_slot_record());
            }
            let (home_id, worktree_id) = (
                binding.home_identity.ok_or_else(invalid_slot_record)?,
                binding.worktree_identity.ok_or_else(invalid_slot_record)?,
            );
            home_id.require(&self.config.home, Path::new(&plan.home))?;
            worktree_id.require(&self.config.home, Path::new(&plan.cwd))?;
            if !Path::new(&plan.cwd).join(".git").is_file() {
                return Err(RuntimeError::rejected(
                    "agent_worktree_invalid",
                    "agent launch cwd is not a prepared worktree",
                ));
            }
            self.validate_slot_launch_plan(&plan.launch)?;
            if !preclaimed {
                crate::conversation::verify_named(Path::new(&plan.home), &plan.conversation_id.0)?;
            }
            {
                let live = self.agents.read().await;
                let dormant = self.dormant_slots.read().await;
                if live.contains_key(&agent)
                    || dormant
                        .get(&agent)
                        .is_some_and(|slot| slot.rt_op_id != operation)
                {
                    return Err(RuntimeError::rejected(
                        "agent_already_open",
                        "agent slot already has a process",
                    ));
                }
                if live.values().any(|entry| entry.launch.cwd == plan.cwd)
                    || dormant.values().any(|slot| {
                        slot.rt_op_id != operation && slot.resources.worktree_path == plan.cwd
                    })
                {
                    return Err(RuntimeError::rejected(
                        "worktree_agent_exists",
                        "worktree already has an agent process",
                    ));
                }
                let occupied = live.len()
                    + dormant
                        .values()
                        .filter(|slot| slot.rt_op_id != operation)
                        .count();
                if occupied >= MAX_AGENT_SLOTS {
                    return Err(RuntimeError::rejected(
                        "agent_capacity_reached",
                        format!("runtime already has its maximum {MAX_AGENT_SLOTS} agent slots"),
                    ));
                }
            }
            if self
                .mutations
                .active(crate::mutation_store::ProcessFilter::Agent(
                    agent.as_str().into(),
                ))
                .await?
            {
                return Err(RuntimeError::rejected(
                    "agent_already_open",
                    "agent slot has a durable open without a completed close",
                ));
            }
            if self
                .mutations
                .active(crate::mutation_store::ProcessFilter::Worktree(
                    plan.cwd.clone(),
                ))
                .await?
            {
                return Err(RuntimeError::rejected(
                    "worktree_agent_exists",
                    "worktree already has a durable agent open",
                ));
            }
            let expected_writer = SlotWriter {
                boot: self.boot_id.clone(),
                operation: operation.to_owned(),
            };
            let writer_claimed = if preclaimed {
                if binding.writer.as_ref() != Some(&expected_writer) {
                    return Err(invalid_slot_record());
                }
                true
            } else {
                match &binding.writer {
                    None => false,
                    Some(writer) if writer == &expected_writer => true,
                    Some(writer) => {
                        self.require_prior_writer_absence(&writer.boot)?;
                        false
                    }
                }
            };
            Ok((resources, writer_claimed))
        }
        .await;
        let (resources, writer_claimed) = match validated {
            Ok(ready) => ready,
            Err(error) => {
                if preclaimed {
                    if let Err(refusal) = self.clear_unspawned_writer(permit, &binding).await? {
                        return Ok(Err(refusal));
                    }
                }
                return Err(error);
            }
        };
        let prepare_ms = elapsed_ms(started);
        let dormant = Arc::new(DormantReopenSlot {
            agent_id: agent,
            rt_op_id: operation.to_owned(),
            conversation_id: plan.conversation_id,
            resources,
            launch: plan.launch,
        });
        Ok(Ok(ConfirmedDormantBatchReopen {
            dormant,
            writer_claimed,
            started,
            prepare_ms,
        }))
    }

    pub(in crate::supervisor) async fn publish_confirmed_conversations_batch(
        &self,
        permit: &MutationPermit,
        operation: &str,
        pending: Vec<(usize, ConfirmedDormantBatchReopen)>,
    ) -> Fenced<Vec<PublishedBatchReopen>> {
        if pending.is_empty() {
            return Ok(Ok(Vec::new()));
        }
        let config = self.config.clone();
        let boot_id = self.boot_id.clone();
        let op = operation.to_owned();
        let published = match self
            .mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let expected_writer = SlotWriter {
                    boot: boot_id.clone(),
                    operation: op.clone(),
                };
                let mut to_write = Vec::new();
                let mut candidates = Vec::with_capacity(pending.len());
                let mut settled = Vec::with_capacity(pending.len());
                for (index, item) in pending {
                    let slot = &item.dormant.agent_id;
                    let binding = match SlotBinding::read(&config, slot) {
                        Ok(Some(binding)) => binding,
                        Ok(None) => {
                            settled.push((
                                None,
                                PublishedBatchReopen {
                                    index,
                                    agent_id: slot.clone(),
                                    outcome: Err(invalid_slot_record()),
                                },
                            ));
                            continue;
                        }
                        Err(error) if !error.retryable => {
                            settled.push((
                                None,
                                PublishedBatchReopen {
                                    index,
                                    agent_id: slot.clone(),
                                    outcome: Err(error),
                                },
                            ));
                            continue;
                        }
                        Err(error) => return Err(error),
                    };
                    let writer_ok = if item.writer_claimed {
                        binding.writer.as_ref() == Some(&expected_writer)
                    } else {
                        binding.writer.is_none()
                            || binding.writer.as_ref() == Some(&expected_writer)
                    };
                    if !writer_ok
                        || binding.conversation.as_ref() != Some(&item.dormant.conversation_id)
                    {
                        settled.push((
                            None,
                            PublishedBatchReopen {
                                index,
                                agent_id: slot.clone(),
                                outcome: Err(invalid_slot_record()),
                            },
                        ));
                        continue;
                    }
                    let needs_write = binding.writer.is_none();
                    if needs_write {
                        let mut updated = binding;
                        updated.writer = Some(expected_writer.clone());
                        to_write.push(updated);
                    }
                    candidates.push((index, item, needs_write));
                }
                let mut write_faults = BTreeMap::new();
                let written = if to_write.is_empty() {
                    HashSet::new()
                } else {
                    crate::supervisor::batch_v4::write_slot_bindings_batch(
                        &config,
                        to_write,
                        &mut write_faults,
                    )
                };
                for (index, item, needs_write) in candidates {
                    let slot = item.dormant.agent_id.clone();
                    if needs_write && !written.contains(&slot) {
                        let error = write_faults
                            .remove(&slot)
                            .unwrap_or_else(invalid_slot_record);
                        settled.push((
                            None,
                            PublishedBatchReopen {
                                index,
                                agent_id: slot,
                                outcome: Err(error),
                            },
                        ));
                        continue;
                    }
                    tracing::info!(
                        event = "agent_slot_operation",
                        action = "reopen_dormant",
                        boot = boot_id.as_str(),
                        slot = slot.as_str(),
                        rt_op_id = op.as_str(),
                        prepare_ms = item.prepare_ms,
                        spawn_ms = 0_u64,
                        verify_startup_ms = 0_u64,
                        total_ms = elapsed_ms(item.started),
                    );
                    let reopened = Reopened {
                        agent_id: slot.clone(),
                        conversation_id: item.dormant.conversation_id.clone(),
                    };
                    settled.push((
                        Some(item.dormant),
                        PublishedBatchReopen {
                            index,
                            agent_id: slot,
                            outcome: Ok(reopened),
                        },
                    ));
                }
                Ok(settled)
            })
            .await?
        {
            Ok(settled) => settled,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let mut results = Vec::with_capacity(published.len());
        {
            let mut dormant_slots = self.dormant_slots.write().await;
            for (dormant, outcome) in published {
                if let Some(dormant) = dormant {
                    dormant_slots.insert(dormant.agent_id.clone(), dormant);
                }
                results.push(outcome);
            }
        }
        Ok(Ok(results))
    }
}

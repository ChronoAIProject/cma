use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use cma_runtime::agent_slot_rules::{admit_durable_open, DurableIdentity, HeldSlot, SlotRefusal};
use cma_runtime::slot_reopen_rules::{
    prepare_reopen_writer, publish_reopen_writer, reopen_admission, reopen_write_confirmed,
    retained_reopen_matches, DormantClaim, PrepareWriter, PublishWriter, ReopenPaths, ReopenWriter,
};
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
        if !retained_reopen_identity(resources, &binding, &plan)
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
            if !retained_reopen_identity(&resources, &binding, &plan)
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
                let live: Vec<_> = live
                    .iter()
                    .map(|(id, entry)| HeldSlot {
                        id: id.as_str(),
                        worktree: &entry.launch.cwd,
                    })
                    .collect();
                let dormant: Vec<_> = dormant
                    .iter()
                    .map(|(id, slot)| DormantClaim {
                        slot: HeldSlot {
                            id: id.as_str(),
                            worktree: &slot.resources.worktree_path,
                        },
                        operation: &slot.rt_op_id,
                    })
                    .collect();
                if let Some(refusal) = reopen_admission(
                    &live,
                    &dormant,
                    operation,
                    agent.as_str(),
                    &plan.cwd,
                    MAX_AGENT_SLOTS,
                ) {
                    return Err(match refusal {
                        SlotRefusal::AlreadyOpen => RuntimeError::rejected(
                            "agent_already_open",
                            "agent slot already has a process",
                        ),
                        SlotRefusal::WorktreeOwned => RuntimeError::rejected(
                            "worktree_agent_exists",
                            "worktree already has an agent process",
                        ),
                        SlotRefusal::CapacityReached => RuntimeError::rejected(
                            "agent_capacity_reached",
                            format!(
                                "runtime already has its maximum {MAX_AGENT_SLOTS} agent slots"
                            ),
                        ),
                    });
                }
            }
            let slot_active = self
                .mutations
                .active(crate::mutation_store::ProcessFilter::Agent(
                    agent.as_str().into(),
                ))
                .await?;
            admit_durable_open(DurableIdentity::Slot, slot_active)
                .map_err(|(code, detail)| RuntimeError::rejected(code, detail))?;
            let worktree_active = self
                .mutations
                .active(crate::mutation_store::ProcessFilter::Worktree(
                    plan.cwd.clone(),
                ))
                .await?;
            admit_durable_open(DurableIdentity::Worktree, worktree_active)
                .map_err(|(code, detail)| RuntimeError::rejected(code, detail))?;
            let writer_claimed = match prepare_reopen_writer(
                binding.writer.as_ref().map(writer_identity),
                ReopenWriter {
                    boot: &self.boot_id,
                    operation,
                },
                preclaimed,
            ) {
                PrepareWriter::Refuse => return Err(invalid_slot_record()),
                PrepareWriter::Reuse => true,
                PrepareWriter::Unclaimed => false,
                PrepareWriter::CheckPriorBoot(boot) => {
                    self.require_prior_writer_absence(boot)?;
                    false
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
                    let needs_write = match publish_reopen_writer(
                        binding.writer.as_ref().map(writer_identity),
                        writer_identity(&expected_writer),
                        item.writer_claimed,
                        binding.conversation.as_ref().map(|id| id.0.as_ref()),
                        item.dormant.conversation_id.0.as_ref(),
                    ) {
                        PublishWriter::Refuse => {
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
                        PublishWriter::Reuse => false,
                        PublishWriter::Record => true,
                    };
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
                    if !reopen_write_confirmed(needs_write, written.contains(&slot)) {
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

// formal: no decision — Borrow both writer fields without normalizing them.
fn writer_identity(writer: &SlotWriter) -> ReopenWriter<'_> {
    ReopenWriter {
        boot: &writer.boot,
        operation: &writer.operation,
    }
}

// formal: core — Forward the original retained paths, adoption and conversation. | slot_reopen_rules::retained_reopen_matches
fn retained_reopen_identity(
    resources: &PreparedAgentResources,
    binding: &SlotBinding,
    plan: &ReopenAgent,
) -> bool {
    retained_reopen_matches(
        ReopenPaths {
            home: &resources.home,
            worktree: &resources.worktree_path,
        },
        ReopenPaths {
            home: &plan.home,
            worktree: &plan.cwd,
        },
        binding.home_adoption.as_ref(),
        binding.conversation.as_ref().map(|id| id.0.as_ref()),
        plan.conversation_id.0.as_ref(),
    )
}

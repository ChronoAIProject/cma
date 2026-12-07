use std::path::Path;

use layer3_adapter::wire::v4::{ReopenAgent, Reopened};

use super::*;
use crate::workspace_removal_paths::{self, Presence};

pub(in crate::supervisor) struct ConfirmedBatchReopen {
    pub agent_id: AgentSlot,
    pub process: Arc<SlotProcess>,
    pub conversation_id: ConversationId,
    pub started: Instant,
    pub prepare_ms: u64,
    pub spawn_ms: u64,
    pub verify_startup_ms: u64,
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

    pub(in crate::supervisor) async fn reopen_slot_unpub(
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
        home_id.require(Path::new(&plan.home))?;
        worktree_id.require(Path::new(&plan.cwd))?;
        // Batch preclaim already verified the named conversation under the same
        // Sandbox permit; codex-native thread/resume still fails closed on corrupt files.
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

    pub(in crate::supervisor) async fn publish_confirmed_conversations_batch(
        &self,
        permit: &MutationPermit,
        operation: &str,
        pending: Vec<(usize, ConfirmedBatchReopen)>,
    ) -> Fenced<Vec<PublishedBatchReopen>> {
        if pending.is_empty() {
            return Ok(Ok(Vec::new()));
        }
        let config = self.config.clone();
        let boot_id = self.boot_id.clone();
        let op = operation.to_owned();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut settled = Vec::with_capacity(pending.len());
                for (index, item) in pending {
                    match commit_confirmed_slot(&config, &item.process, &item.conversation_id) {
                        Ok(()) => {
                            tracing::info!(
                                event = "agent_slot_operation",
                                action = "reopen",
                                boot = boot_id.as_str(),
                                slot = item.agent_id.as_str(),
                                rt_op_id = op.as_str(),
                                prepare_ms = item.prepare_ms,
                                spawn_ms = item.spawn_ms,
                                verify_startup_ms = item.verify_startup_ms,
                                total_ms = elapsed_ms(item.started),
                            );
                            settled.push(PublishedBatchReopen {
                                index,
                                agent_id: item.agent_id.clone(),
                                outcome: Ok(Reopened {
                                    agent_id: item.agent_id,
                                    conversation_id: item.conversation_id,
                                }),
                            });
                        }
                        Err(error) if !error.retryable => {
                            settled.push(PublishedBatchReopen {
                                index,
                                agent_id: item.agent_id,
                                outcome: Err(error),
                            });
                        }
                        Err(error) => return Err(error),
                    }
                }
                Ok(settled)
            })
            .await
    }
}

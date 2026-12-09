use std::sync::Arc;

use layer3_adapter::wire::v4::{AgentProcessPlan, PreparedAgentResources};
use layer3_adapter::{AgentHomePlan, ConversationId};
use tokio::time::Instant;

use super::super::agent::receipts::{invalid_slot_record, SlotBinding};
use super::super::agent::slot_v4::{SlotProcess, OPEN_TIMEOUT};
use super::super::Supervisor;
use super::slot_workspace;
use crate::agent_home::StagedHome;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit};

pub(super) enum PreparedSlot {
    Ready {
        binding: SlotBinding,
        pending_initial_home: Option<AgentHomePlan>,
    },
    EarlyInitialized(EarlyInitializedSlot),
}

pub(super) struct EarlyInitializedSlot {
    pub(super) binding: SlotBinding,
    pub(super) process: Arc<SlotProcess>,
    pub(super) initialized: serde_json::Value,
    pub(super) spawn_ms: u64,
    pub(super) verify_started: Instant,
    pub(super) deadline: Instant,
}

struct EarlySpawned {
    process: Arc<SlotProcess>,
    spawn_ms: u64,
    verify_started: Instant,
    deadline: Instant,
    init_result: Result<serde_json::Value>,
}

impl Supervisor {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn prepare_fresh_overlapped(
        &self,
        permit: &MutationPermit,
        operation: &str,
        binding: SlotBinding,
        plan: &AgentHomePlan,
        home_stage: StagedHome,
        launch: &AgentProcessPlan,
        worktree_guard: tokio::sync::MutexGuard<'_, ()>,
    ) -> Fenced<EarlyInitializedSlot> {
        let resources = binding.resources.clone().ok_or_else(invalid_slot_record)?;
        let (wt_failed_tx, mut wt_failed_rx) = tokio::sync::watch::channel(false);
        let wt_failed_tx_ref = &wt_failed_tx;
        let worktree_fut = async {
            let from = std::time::Instant::now();
            let outcome: Fenced<SlotBinding> = async {
                let updated = match self
                    .prepare_worktree_stage(permit, binding.clone(), &worktree_guard, None)
                    .await?
                {
                    Ok((updated, _)) => updated,
                    Err(refusal) => return Ok(Err(refusal)),
                };
                if let Err(refusal) = self
                    .publish_slot_worktree_locked(permit, &updated, &worktree_guard)
                    .await?
                {
                    return Ok(Err(refusal));
                }
                Ok(Ok(updated))
            }
            .await;
            crate::provider_startup_wait::worktree(from, std::time::Instant::now());
            if !matches!(outcome, Ok(Ok(_))) {
                let _ = wt_failed_tx_ref.send(true);
            }
            outcome
        };
        let home_and_init_fut = async {
            crate::agent_home::populate_home_stage(&self.config, &self.http, plan, &home_stage)
                .await?;
            let adoption = binding
                .home_adoption
                .as_ref()
                .ok_or_else(invalid_slot_record)?;
            adoption.replacement.require(&home_stage.staging)?;
            if *wt_failed_rx.borrow() {
                return Err(RuntimeError::unavailable(
                    "worktree_prepare_failed",
                    "aborted early spawn after worktree failure",
                ));
            }
            let spawn_started = Instant::now();
            let process = match self
                .spawn_and_register_early_slot_process(
                    permit,
                    operation,
                    &resources,
                    launch.clone(),
                    plan.clone(),
                    &worktree_guard,
                )
                .await?
            {
                Ok(process) => process,
                Err(refusal) => return Ok(Err(refusal)),
            };
            let spawn_ms = elapsed_ms(spawn_started);
            process.set_opening(permit);
            let verify_started = Instant::now();
            let deadline = verify_started + OPEN_TIMEOUT;
            let init_result = tokio::select! {
                biased;
                Ok(_) = wt_failed_rx.wait_for(|failed| *failed) => Err(RuntimeError::unavailable(
                    "worktree_prepare_failed",
                    "cancelled startup initialize after worktree failure",
                )),
                res = process.verify_initialize(deadline) => res,
            };
            Ok(Ok(EarlySpawned {
                process,
                spawn_ms,
                verify_started,
                deadline,
                init_result,
            }))
        };
        let (worktree_outcome, early_outcome) = tokio::join!(worktree_fut, home_and_init_fut);
        // Release worktree_gate before any stop_owned_slot or trash_slot_artifacts cleanup.
        drop(worktree_guard);

        match (worktree_outcome, early_outcome) {
            (
                Ok(Ok(updated)),
                Ok(Ok(EarlySpawned {
                    process,
                    spawn_ms,
                    verify_started,
                    deadline,
                    init_result: Ok(initialized),
                })),
            ) => Ok(Ok(EarlyInitializedSlot {
                binding: updated,
                process,
                initialized,
                spawn_ms,
                verify_started,
                deadline,
            })),
            (
                Ok(Ok(_)),
                Ok(Ok(EarlySpawned {
                    init_result: Err(error),
                    ..
                })),
            ) => {
                if let Err(refusal) = self.stop_owned_slot(permit, &resources.agent_id).await? {
                    return Ok(Err(refusal));
                }
                if !error.retryable {
                    return self
                        .trash_failed_open_slot(permit, operation, &resources, error)
                        .await;
                }
                Err(error)
            }
            (Ok(Ok(_)), Ok(Err(refusal))) => Ok(Err(refusal)),
            (Ok(Ok(_)), Err(error)) => {
                if !error.retryable {
                    return self
                        .trash_failed_open_slot(permit, operation, &resources, error)
                        .await;
                }
                Err(error)
            }
            (worktree_failure, early) => {
                if matches!(early, Ok(Ok(_))) {
                    if let Err(refusal) = self.stop_owned_slot(permit, &resources.agent_id).await? {
                        return Ok(Err(refusal));
                    }
                }
                match worktree_failure {
                    Ok(Err(refusal)) => Ok(Err(refusal)),
                    Err(error)
                        if error.code == "worktree_add_indeterminate" && !error.retryable =>
                    {
                        self.record_checkout_refusal(permit, binding, error.detail)
                            .await
                    }
                    Err(error) if !error.retryable => {
                        if let Some(current) = SlotBinding::read(&self.config, &resources.agent_id)?
                        {
                            let workspace = slot_workspace(permit, &resources.agent_id)?;
                            if current.workspace == workspace
                                && current.operation == operation
                                && current.resources.as_ref() == Some(&resources)
                                && current.writer.is_none()
                            {
                                if let Err(refusal) = self
                                    .trash_slot_artifacts(permit, operation, current)
                                    .await?
                                {
                                    return Ok(Err(refusal));
                                }
                            }
                        }
                        Err(error)
                    }
                    Err(error) => Err(error),
                    Ok(Ok(_)) => unreachable!(),
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn finish_early_slot_process(
        &self,
        permit: &MutationPermit,
        resources: &PreparedAgentResources,
        process: Arc<SlotProcess>,
        initialized: &serde_json::Value,
        spawn_ms: u64,
        verify_started: Instant,
        deadline: Instant,
    ) -> Fenced<(ConversationId, u64, u64)> {
        let confirmed = match process
            .confirm_session(
                crate::bridge::StartupConversation::New,
                initialized,
                deadline,
            )
            .await
        {
            Ok(confirmed) => confirmed,
            Err(error) => {
                if let Err(refusal) = self.stop_owned_slot(permit, &resources.agent_id).await? {
                    return Ok(Err(refusal));
                }
                return Err(error);
            }
        };
        let verify_ms = elapsed_ms(verify_started);
        self.publish_confirmed_conversation(permit, process, confirmed, spawn_ms, verify_ms)
            .await
    }

    pub(super) async fn trash_failed_open_slot<T>(
        &self,
        permit: &MutationPermit,
        operation: &str,
        resources: &PreparedAgentResources,
        error: RuntimeError,
    ) -> Fenced<T> {
        let workspace = slot_workspace(permit, &resources.agent_id)?;
        let binding = SlotBinding::read(&self.config, &resources.agent_id)?
            .ok_or_else(invalid_slot_record)?;
        binding.require_workspace(workspace)?;
        if binding.operation != operation
            || binding.resources.as_ref() != Some(resources)
            || binding.writer.is_some()
        {
            return Err(invalid_slot_record());
        }
        match self
            .trash_slot_artifacts(permit, operation, binding)
            .await?
        {
            Ok(()) => Err(error),
            Err(refusal) => Ok(Err(refusal)),
        }
    }
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

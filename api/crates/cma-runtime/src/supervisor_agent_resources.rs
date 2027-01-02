//! Ordered preparation under the supervisor's existing mutation critical section.
use super::agent::receipts::{invalid_slot_record, DirectoryIdentity, SlotBinding};
use super::agent_process::SlotSpawnMode;
use super::agent_validation::conflict_evidence::WorktreeConflictCleanupEvidence;
use super::Supervisor;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::workspace_removal_paths::{self, Presence};
use cma_runtime::start_agent_open::{
    open_checkout_failure, open_checkout_preparation, open_confirmation, open_home_adoption,
    open_slot_binding, open_spawn_plan, OpenCheckoutPreparation, OpenConfirmation,
    OpenHomeAdoption, OpenSlotBinding, OpenSlotIdentity, OpenSpawnPlan, RetainedOpenSlot,
};
use cma_runtime_wire::wire::v4::{
    AgentResourcePlan, OpenAgentCompletePayload, OpenAgentCompleteReceipt, PreparedAgentResources,
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::supervisor) struct CheckoutRefusal {
    pub authority_fence: u64,
    pub detail: String,
}

#[path = "supervisor_agent_open_fast.rs"]
mod open_fast;
#[path = "supervisor_agent_slot_purge.rs"]
mod slot_purge;

use open_fast::PreparedSlot;

impl Supervisor {
    pub(crate) async fn open_agent_complete_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: OpenAgentCompletePayload,
    ) -> Fenced<OpenAgentCompleteReceipt> {
        let started = std::time::Instant::now();
        self.require_preparation().await?;
        self.validate_slot_launch_plan(&request.launch)?;
        let prepared = match self
            .prepare_slot_artifacts_inner(
                permit,
                &request.rt_op_id,
                request.resources,
                true,
                Some(&request.launch),
            )
            .await?
        {
            Ok(prepared) => prepared,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let prepare_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (resources, confirmed) = match prepared {
            PreparedSlot::Ready {
                binding,
                pending_initial_home,
            } => {
                let resources = binding.resources.clone().ok_or_else(invalid_slot_record)?;
                let spawn_mode = match open_spawn_plan(pending_initial_home) {
                    OpenSpawnPlan::ClaimWriter => SlotSpawnMode::ClaimWriter,
                    OpenSpawnPlan::FreshHome(home) => SlotSpawnMode::FreshHome(home),
                };
                let confirmed = self
                    .confirm_slot_process(
                        permit,
                        &request.rt_op_id,
                        &resources,
                        request.launch,
                        None,
                        spawn_mode,
                    )
                    .await;
                (resources, confirmed)
            }
            PreparedSlot::EarlyInitialized(early) => {
                let resources = early
                    .binding
                    .resources
                    .clone()
                    .ok_or_else(invalid_slot_record)?;
                let confirmed = self
                    .finish_early_slot_process(
                        permit,
                        &resources,
                        early.process,
                        &early.initialized,
                        early.spawn_ms,
                        early.verify_started,
                        early.deadline,
                    )
                    .await;
                (resources, confirmed)
            }
        };
        let confirmation = open_confirmation(confirmed.map_err(|error| (error.retryable, error)));
        let (conversation, spawn_ms, verify_startup_ms) = match confirmation {
            OpenConfirmation::Started(confirmed) => confirmed,
            OpenConfirmation::Refused(refusal) => return Ok(Err(refusal)),
            OpenConfirmation::CleanUp(error) => {
                return self
                    .trash_failed_open_slot(permit, &request.rt_op_id, &resources, error)
                    .await;
            }
            OpenConfirmation::Retry(error) => return Err(error),
        };
        let total_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::info!(
            event = "agent_slot_operation",
            action = "open_complete",
            boot = self.boot_id,
            slot = resources.agent_id.as_str(),
            rt_op_id = request.rt_op_id,
            outcome = "conversation_confirmed",
            prepare_ms,
            spawn_ms,
            verify_startup_ms,
            total_ms,
        );
        let receipt = OpenAgentCompleteReceipt {
            rt_op_id: request.rt_op_id,
            resources,
            conversation_id: conversation,
        };
        self.validate_open_agent_receipt(permit, &receipt).await?;
        Ok(Ok(receipt))
    }

    #[cfg(test)]
    pub(in crate::supervisor) async fn prepare_slot_artifacts(
        &self,
        permit: &MutationPermit,
        operation: &str,
        request: AgentResourcePlan,
    ) -> Fenced<SlotBinding> {
        match self
            .prepare_slot_artifacts_inner(permit, operation, request, false, None)
            .await?
        {
            Ok(PreparedSlot::Ready { binding, .. }) => Ok(Ok(binding)),
            Ok(PreparedSlot::EarlyInitialized(early)) => Ok(Ok(early.binding)),
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    async fn prepare_slot_artifacts_inner(
        &self,
        permit: &MutationPermit,
        operation: &str,
        request: AgentResourcePlan,
        defer_home_publish: bool,
        early_launch: Option<&cma_runtime_wire::wire::v4::AgentProcessPlan>,
    ) -> Fenced<PreparedSlot> {
        let MutationScope::AgentSlot { workspace, slot } = permit.scope() else {
            return Err(invalid_slot_record());
        };
        if request.agent_id.as_str() != slot {
            return Err(invalid_slot_record());
        }
        let home = self.config.agent_home(slot);
        crate::paths::safe_component(&request.worktree.name, "worktree name")?;
        crate::paths::safe_component(&request.worktree.workspace, "workspace name")?;
        if workspace_removal_paths::inspect_live(
            &self.config.home,
            workspace,
            &request.worktree.workspace,
        )? != Presence::Original
        {
            return Err(invalid_slot_record());
        }
        let worktree = crate::worktree::expected_path(
            &self.config.home,
            &request.worktree.workspace,
            &request.worktree.name,
        );
        let (agent_id, worktree_target, base) = (
            request.agent_id.clone(),
            request.worktree.clone(),
            request.base.clone(),
        );
        let plan = slot_home_plan(operation, request);
        // Serialize target claim, worktree staging, and final publication under
        // worktree_gate, overlapping fresh home staging concurrently behind git.
        let (mut binding, fresh_home_stage, home_populated) = {
            let worktree_guard = self.worktree_gate.lock().await;
            let mut prior = SlotBinding::read(&self.config, &agent_id)?;
            let requested = OpenSlotIdentity {
                operation,
                workspace,
                worktree_workspace: &worktree_target.workspace,
                worktree: &worktree_target.name,
            };
            let mut can_resume = true;
            let mut cleanup_evidence = None;
            let route = loop {
                let existing = prior.as_ref().map(|binding| RetainedOpenSlot {
                    identity: OpenSlotIdentity {
                        operation: &binding.operation,
                        workspace: &binding.workspace,
                        worktree_workspace: &binding.worktree.workspace,
                        worktree: &binding.worktree.name,
                    },
                    cleanup: binding.worktree_conflict_cleanup,
                    refused_fence: binding
                        .checkout_refusal
                        .as_ref()
                        .map(|refusal| refusal.authority_fence),
                });
                let evidence = cleanup_evidence.as_ref().map(
                    |evidence: &Option<WorktreeConflictCleanupEvidence>| {
                        evidence.as_ref().map(|evidence| {
                            (evidence.operation.as_str(), evidence.workspace_id.as_str())
                        })
                    },
                );
                let route = open_slot_binding(
                    requested,
                    existing,
                    permit.accepted_fence(),
                    evidence,
                    can_resume,
                );
                match route {
                    OpenSlotBinding::ResumeCleanup => {
                        let previous = prior
                            .as_ref()
                            .expect("cleanup has an existing binding")
                            .clone();
                        if let Err(refusal) = self
                            .resume_conflicting_worktree_cleanup(permit, &previous, &worktree_guard)
                            .await?
                        {
                            return Ok(Err(refusal));
                        }
                        prior = SlotBinding::read(&self.config, &agent_id)?;
                        can_resume = false;
                    }
                    OpenSlotBinding::ReadCleanupEvidence => {
                        cleanup_evidence = Some(WorktreeConflictCleanupEvidence::read(
                            &self.config,
                            &agent_id,
                        )?);
                    }
                    OpenSlotBinding::Refuse => return Err(invalid_slot_record()),
                    selected => break selected,
                }
            };
            let (mut binding, fresh_home_stage) = match route {
                OpenSlotBinding::Reuse => (prior.expect("a replay retains its binding"), None),
                OpenSlotBinding::Create | OpenSlotBinding::Replace => {
                    let base_commit = match self
                        .resolve_slot_base_commit_before_binding(
                            permit,
                            operation,
                            (&agent_id, &worktree_target, &base),
                            prior.is_none(),
                            &worktree_guard,
                        )
                        .await?
                    {
                        Ok(commit) => commit,
                        Err(refusal) => return Ok(Err(refusal)),
                    };
                    let branch = crate::worktree::slot_branch(&worktree_target.name, operation);
                    let mut created = SlotBinding {
                        slot: agent_id.clone(),
                        workspace: workspace.clone(),
                        worktree: worktree_target.clone(),
                        operation: operation.to_owned(),
                        resources: Some(PreparedAgentResources {
                            agent_id: agent_id.clone(),
                            worktree_path: worktree.to_string_lossy().into_owned(),
                            branch,
                            base_commit,
                            home: home.to_string_lossy().into_owned(),
                        }),
                        home_identity: None,
                        home_plan_digest: None,
                        home_adoption: None,
                        worktree_identity: None,
                        worktree_stage_attempt: 0,
                        worktree_conflict_cleanup: false,
                        checkout_refusal: None,
                        registration: None,
                        conversation: None,
                        writer: None,
                    };
                    let config = self.config.clone();
                    let home_plan = plan.clone();
                    match self
                        .mutations
                        .mutation_ledger()?
                        .publish_mutation(permit, move || {
                            let mut dirty = std::collections::BTreeSet::new();
                            let (home_stage, stage_attempt) =
                                crate::agent_home::create_home_stage_deferred(
                                    &config, &home_plan, false, &mut dirty,
                                )?;
                            super::agent::reserve_worktree_stage_dir(
                                &config,
                                &mut created,
                                &mut dirty,
                            )?;
                            created.home_adoption = Some(super::agent::receipts::HomeAdoption {
                                operation: home_plan.operation_id,
                                replacement: DirectoryIdentity::inspect(
                                    &config.home,
                                    &home_stage.staging,
                                )?
                                .ok_or_else(invalid_slot_record)?,
                                plan_digest: home_plan.request_sha256,
                                populated: false,
                                stage_attempt,
                            });
                            created.write_with_dirty_dirs(&config, dirty)?;
                            WorktreeConflictCleanupEvidence::remove_if_present(
                                &config,
                                &created.slot,
                            )?;
                            Ok((created, Some(home_stage)))
                        })
                        .await?
                    {
                        Ok(created) => created,
                        Err(refusal) => return Ok(Err(refusal)),
                    }
                }
                _ => unreachable!("a binding route has been selected"),
            };
            let preparation = open_checkout_preparation(
                binding.checkout_refusal.as_ref(),
                binding.worktree_conflict_cleanup,
                binding.registration.as_ref(),
                binding.home_identity.as_ref(),
                binding.writer.as_ref(),
                fresh_home_stage.as_ref(),
                early_launch,
            );
            let stage_worktree = match preparation {
                OpenCheckoutPreparation::CheckoutRefused(refusal) => {
                    return Err(RuntimeError::rejected(
                        "agent_worktree_checkout_retained",
                        refusal.detail.clone(),
                    ));
                }
                OpenCheckoutPreparation::ResumeCleanup => {
                    if let Err(refusal) = self
                        .resume_conflicting_worktree_cleanup(permit, &binding, &worktree_guard)
                        .await?
                    {
                        return Ok(Err(refusal));
                    }
                    return Err(invalid_slot_record());
                }
                OpenCheckoutPreparation::Early(launch) => {
                    let home_stage =
                        fresh_home_stage.expect("an early launch has a fresh Home stage");
                    return match self
                        .prepare_fresh_overlapped(
                            permit,
                            operation,
                            binding,
                            &plan,
                            home_stage,
                            launch,
                            worktree_guard,
                        )
                        .await?
                    {
                        Ok(early) => Ok(Ok(PreparedSlot::EarlyInitialized(early))),
                        Err(refusal) => Ok(Err(refusal)),
                    };
                }
                OpenCheckoutPreparation::Stage => true,
                OpenCheckoutPreparation::Publish => false,
            };
            let mut home_populated = false;
            if stage_worktree {
                let concurrent_home = fresh_home_stage.as_ref().map(|stage| (&plan, stage));
                match self
                    .prepare_worktree_stage(
                        permit,
                        binding.clone(),
                        &worktree_guard,
                        concurrent_home,
                    )
                    .await
                {
                    Ok(Ok((updated, populated))) => {
                        binding = updated;
                        home_populated = populated;
                    }
                    Ok(Err(refusal)) => return Ok(Err(refusal)),
                    Err(error) if open_checkout_failure(&error.code, error.retryable) => {
                        return self
                            .record_checkout_refusal(permit, binding, error.detail)
                            .await;
                    }
                    Err(error) => return Err(error),
                };
            }
            if let Err(refusal) = self
                .publish_slot_worktree_locked(permit, &binding, &worktree_guard)
                .await?
            {
                return Ok(Err(refusal));
            }
            (binding, fresh_home_stage, home_populated)
        };
        if binding.home_identity.is_none() {
            let observed_adoption = binding
                .home_adoption
                .as_ref()
                .map(|adoption| (adoption.replacement.inode(), adoption.populated));
            let mut final_inode = None;
            let home_ready = loop {
                match open_home_adoption(
                    home_populated,
                    fresh_home_stage.as_ref(),
                    observed_adoption,
                    final_inode,
                ) {
                    OpenHomeAdoption::VerifyStage(stage) => {
                        let adoption = binding
                            .home_adoption
                            .as_mut()
                            .ok_or_else(invalid_slot_record)?;
                        adoption
                            .replacement
                            .require(&self.config.home, &stage.staging)?;
                        adoption.populated = true;
                        break true;
                    }
                    OpenHomeAdoption::InspectFinal => {
                        final_inode = Some(
                            DirectoryIdentity::inspect(&self.config.home, &home)?
                                .map(DirectoryIdentity::inode),
                        );
                    }
                    OpenHomeAdoption::MarkPopulated => {
                        let adoption = binding
                            .home_adoption
                            .as_mut()
                            .ok_or_else(invalid_slot_record)?;
                        adoption.populated = true;
                        break true;
                    }
                    OpenHomeAdoption::Ready => break true,
                    OpenHomeAdoption::Populate => break false,
                    OpenHomeAdoption::Refuse => return Err(invalid_slot_record()),
                }
            };
            if !home_ready {
                let (mut claimed, stage) = match self
                    .reserve_slot_home_stage(permit, binding, &plan, false)
                    .await?
                {
                    Ok(claimed) => claimed,
                    Err(refusal) => return Ok(Err(refusal)),
                };
                crate::agent_home::populate_home_stage(&self.config, &self.http, &plan, &stage)
                    .await?;
                let adoption = claimed
                    .home_adoption
                    .as_mut()
                    .ok_or_else(invalid_slot_record)?;
                adoption
                    .replacement
                    .require(&self.config.home, &stage.staging)?;
                adoption.populated = true;
                binding = claimed;
            }
            if defer_home_publish {
                return Ok(Ok(PreparedSlot::Ready {
                    binding,
                    pending_initial_home: Some(plan),
                }));
            }
            let config = self.config.clone();
            let checkpoint = binding;
            binding = match self
                .mutations
                .mutation_ledger()?
                .publish_mutation(permit, move || {
                    checkpoint.publish_initial_home(&config, &plan, None)
                })
                .await?
            {
                Ok(binding) => binding,
                Err(refusal) => return Ok(Err(refusal)),
            };
        } else if let Some(expected) = binding.home_identity {
            if DirectoryIdentity::inspect(&self.config.home, &home)?.is_none() {
                let staged = crate::agent_home::StagedHome {
                    staging: crate::agent_home::staging_path(
                        &self.config,
                        binding.slot.as_str(),
                        operation,
                    ),
                    target: home,
                };
                let root = self.config.home.clone();
                if let Err(refusal) = self
                    .mutations
                    .mutation_ledger()?
                    .publish_mutation(permit, move || {
                        expected.require(&root, &staged.staging)?;
                        staged.publish().map(|_| ())
                    })
                    .await?
                {
                    return Ok(Err(refusal));
                }
            } else {
                expected.require(&self.config.home, &home)?;
            }
        }
        Ok(Ok(PreparedSlot::Ready {
            binding,
            pending_initial_home: None,
        }))
    }

    pub(in crate::supervisor) async fn write_slot_binding(
        &self,
        permit: &MutationPermit,
        binding: SlotBinding,
    ) -> Fenced<()> {
        let config = self.config.clone();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || binding.write(&config))
            .await
    }
}

pub(super) fn slot_workspace<'a>(
    permit: &'a MutationPermit,
    agent: &cma_runtime_wire::agent::AgentSlot,
) -> Result<&'a str> {
    match permit.scope() {
        MutationScope::AgentSlot { workspace, slot } if slot == agent.as_str() => Ok(workspace),
        _ => Err(invalid_slot_record()),
    }
}

pub(super) fn slot_home_plan(
    operation: &str,
    request: AgentResourcePlan,
) -> cma_runtime_wire::agent::AgentHomePlan {
    let mut plan = cma_runtime_wire::agent::AgentHomePlan {
        operation_id: operation.to_owned(),
        request_sha256: String::new(),
        agent_id: request.agent_id,
        files: request.files,
        symlinks: request.symlinks,
        skills: request.skills,
    };
    plan.request_sha256 = plan.payload_sha256();
    plan
}

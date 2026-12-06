//! Ordered preparation under the supervisor's existing mutation critical section.
use super::agent::receipts::{invalid_slot_record, DirectoryIdentity, SlotBinding};
use super::agent_validation::conflict_evidence::WorktreeConflictCleanupEvidence;
use super::Supervisor;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::workspace_removal_paths::{self, Presence};
use layer3_adapter::wire::v4::{
    AgentResourcePlan, InstallSkillPayload, InstallSkillReceipt, OpenAgentCompletePayload,
    OpenAgentCompleteReceipt, PreparedAgentResources,
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::supervisor) struct CheckoutRefusal {
    pub authority_fence: u64,
    pub detail: String,
}

#[path = "supervisor_agent_slot_purge.rs"]
mod slot_purge;

impl Supervisor {
    pub(crate) async fn validate_open_agent_receipt(
        &self,
        permit: &MutationPermit,
        receipt: &OpenAgentCompleteReceipt,
    ) -> Result<()> {
        let resources = &receipt.resources;
        let workspace = slot_workspace(permit, &resources.agent_id)?;
        let not_live = || {
            RuntimeError::unavailable(
                "agent_process_not_live",
                "the original OpenAgentComplete writer is no longer live",
            )
        };
        let binding = SlotBinding::read(&self.config, &resources.agent_id)?.ok_or_else(not_live)?;
        binding.require_workspace(workspace)?;
        if binding.operation != receipt.rt_op_id
            || binding.resources.as_ref() != Some(resources)
            || binding.conversation.as_ref() != Some(&receipt.conversation_id)
            || binding.writer.as_ref().is_none_or(|writer| {
                writer.boot != self.boot_id || writer.operation != receipt.rt_op_id
            })
        {
            return Err(not_live());
        }
        let agents = self.agents.read().await;
        let process = agents
            .get(&resources.agent_id)
            .and_then(|process| process.slot.as_ref())
            .ok_or_else(not_live)?;
        if process.attachment_launch_key(&receipt.rt_op_id).as_deref()
            != Some(receipt.rt_op_id.as_str())
            || !process.confirms_conversation(&receipt.conversation_id)
        {
            return Err(not_live());
        }
        Ok(())
    }

    pub(crate) async fn install_skill_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: InstallSkillPayload,
    ) -> Fenced<InstallSkillReceipt> {
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        self.require_credentialed().await?;
        let slot = &request.install.agent_id;
        let workspace = slot_workspace(permit, slot)?;
        let binding = SlotBinding::read(&self.config, slot)?.ok_or_else(invalid_slot_record)?;
        binding.require_workspace(workspace)?;
        let expected_home = binding.home_identity.ok_or_else(invalid_slot_record)?;
        let check = || {
            let current = SlotBinding::read(&self.config, slot)?.ok_or_else(invalid_slot_record)?;
            if !current.same_writer_lineage(&binding)
                || current.home_adoption.is_some()
                || workspace_removal_paths::inspect_live(
                    &self.config.home,
                    workspace,
                    &binding.worktree.workspace,
                )? != Presence::Original
            {
                return Err(invalid_slot_record());
            }
            expected_home.require(&self.config.agent_home(slot.as_str()))
        };
        let installed = crate::agent_skill_install::install_guarded(
            &self.config,
            &self.http,
            &request.install,
            &check,
        )
        .await?;
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        Ok(Ok(InstallSkillReceipt {
            rt_op_id: request.rt_op_id,
            installed,
        }))
    }

    pub(crate) async fn open_agent_complete_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: OpenAgentCompletePayload,
    ) -> Fenced<OpenAgentCompleteReceipt> {
        let started = std::time::Instant::now();
        self.require_preparation().await?;
        self.validate_slot_launch_plan(&request.launch)?;
        let binding = match self
            .prepare_slot_artifacts(permit, &request.rt_op_id, request.resources)
            .await?
        {
            Ok(binding) => binding,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let prepare_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let resources = binding.resources.clone().ok_or_else(invalid_slot_record)?;
        let (conversation, spawn_ms, verify_startup_ms) = match self
            .confirm_slot_process(permit, &request.rt_op_id, &resources, request.launch, None)
            .await
        {
            Ok(Ok(confirmed)) => confirmed,
            Ok(Err(refusal)) => return Ok(Err(refusal)),
            Err(error) if !error.retryable => {
                let mut binding = binding;
                binding.writer = None;
                match self
                    .trash_slot_artifacts(permit, &request.rt_op_id, binding)
                    .await?
                {
                    Ok(()) => return Err(error),
                    Err(refusal) => return Ok(Err(refusal)),
                }
            }
            Err(error) => return Err(error),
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

    pub(in crate::supervisor) async fn prepare_slot_artifacts(
        &self,
        permit: &MutationPermit,
        operation: &str,
        request: AgentResourcePlan,
    ) -> Fenced<SlotBinding> {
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
        // Serialize target claim, worktree staging, and final publication under
        // worktree_gate, releasing it before home staging and Codex startup.
        let mut binding = {
            let worktree_guard = self.worktree_gate.lock().await;
            let mut prior = SlotBinding::read(&self.config, &request.agent_id)?;
            if let Some(previous) = prior
                .as_ref()
                .filter(|binding| {
                    binding.worktree_conflict_cleanup
                        && binding.workspace == *workspace
                        && !(binding.operation == operation && binding.worktree == request.worktree)
                })
                .cloned()
            {
                if let Err(refusal) = self
                    .resume_conflicting_worktree_cleanup(permit, &previous, &worktree_guard)
                    .await?
                {
                    return Ok(Err(refusal));
                }
                prior = SlotBinding::read(&self.config, &request.agent_id)?;
            }
            let mut binding = match prior {
                Some(binding)
                    if binding.operation == operation
                        && binding.workspace == *workspace
                        && binding.worktree == request.worktree =>
                {
                    binding
                }
                prior => {
                    if let Some(previous) = &prior {
                        if previous.workspace != *workspace
                            || previous.worktree.workspace != request.worktree.workspace
                            || previous.worktree == request.worktree
                            || previous.checkout_refusal.as_ref().is_none_or(|failure| {
                                permit.accepted_fence() <= failure.authority_fence
                            })
                        {
                            return Err(invalid_slot_record());
                        }
                    } else if WorktreeConflictCleanupEvidence::read(
                        &self.config,
                        &request.agent_id,
                    )?
                    .is_some_and(|evidence| {
                        evidence.operation == operation && evidence.workspace_id == *workspace
                    }) {
                        return Err(invalid_slot_record());
                    }
                    let base_commit = match self
                        .resolve_slot_base_commit_before_binding(
                            permit,
                            operation,
                            &request,
                            prior.is_none(),
                            &worktree_guard,
                        )
                        .await?
                    {
                        Ok(commit) => commit,
                        Err(refusal) => return Ok(Err(refusal)),
                    };
                    let branch = crate::worktree::slot_branch(&request.worktree.name, operation);
                    let binding = SlotBinding {
                        slot: request.agent_id.clone(),
                        workspace: workspace.clone(),
                        worktree: request.worktree.clone(),
                        operation: operation.to_owned(),
                        resources: Some(PreparedAgentResources {
                            agent_id: request.agent_id.clone(),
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
                    let mut created = binding;
                    match self
                        .mutations
                        .mutation_ledger()?
                        .publish_mutation(permit, move || {
                            super::agent::reserve_worktree_stage_dir(&config, &mut created)?;
                            created.write(&config)?;
                            WorktreeConflictCleanupEvidence::remove_if_present(
                                &config,
                                &created.slot,
                            )?;
                            Ok(created)
                        })
                        .await?
                    {
                        Ok(binding) => binding,
                        Err(refusal) => return Ok(Err(refusal)),
                    }
                }
            };
            if let Some(refusal) = &binding.checkout_refusal {
                return Err(RuntimeError::rejected(
                    "agent_worktree_checkout_retained",
                    refusal.detail.clone(),
                ));
            }
            if binding.worktree_conflict_cleanup {
                if let Err(refusal) = self
                    .resume_conflicting_worktree_cleanup(permit, &binding, &worktree_guard)
                    .await?
                {
                    return Ok(Err(refusal));
                }
                return Err(invalid_slot_record());
            }
            if binding.registration.is_none() {
                binding = match self
                    .prepare_worktree_stage(permit, binding.clone(), &worktree_guard)
                    .await
                {
                    Ok(Ok(binding)) => binding,
                    Ok(Err(refusal)) => return Ok(Err(refusal)),
                    Err(error)
                        if error.code == "worktree_add_indeterminate" && !error.retryable =>
                    {
                        let config = self.config.clone();
                        let refusal = CheckoutRefusal {
                            authority_fence: permit.accepted_fence(),
                            detail: error.detail.clone(),
                        };
                        let retained = self
                            .mutations
                            .mutation_ledger()?
                            .publish_mutation(permit, move || {
                                let mut current = SlotBinding::read(&config, &binding.slot)?
                                    .ok_or_else(invalid_slot_record)?;
                                if current.operation != binding.operation
                                    || current.workspace != binding.workspace
                                    || current.worktree != binding.worktree
                                    || current.registration.is_some()
                                    || current.home_identity.is_some()
                                    || current.home_adoption.is_some()
                                    || current.conversation.is_some()
                                    || current.writer.is_some()
                                    || DirectoryIdentity::inspect(
                                        &config.agent_home(current.slot.as_str()),
                                    )?
                                    .is_some()
                                {
                                    return Err(invalid_slot_record());
                                }
                                // Keep this evidence across a lost response or runtime restart.
                                current.checkout_refusal = Some(refusal);
                                current.write(&config)
                            })
                            .await?;
                        return match retained {
                            Ok(()) => Err(RuntimeError::rejected(
                                "agent_worktree_checkout_retained",
                                error.detail,
                            )),
                            Err(refusal) => Ok(Err(refusal)),
                        };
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
            binding
        };
        if binding.home_identity.is_none() {
            let plan = slot_home_plan(operation, request);
            let home_ready = match binding.home_adoption.as_mut() {
                Some(adoption) if adoption.populated => true,
                Some(adoption)
                    if DirectoryIdentity::inspect(&home)? == Some(adoption.replacement) =>
                {
                    adoption.populated = true;
                    true
                }
                _ => false,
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
                adoption.replacement.require(&stage.staging)?;
                adoption.populated = true;
                binding = claimed;
            }
            let config = self.config.clone();
            let checkpoint = binding;
            binding = match self
                .mutations
                .mutation_ledger()?
                .publish_mutation(permit, move || {
                    checkpoint.publish_initial_home(&config, &plan)
                })
                .await?
            {
                Ok(binding) => binding,
                Err(refusal) => return Ok(Err(refusal)),
            };
        } else if let Some(expected) = binding.home_identity {
            if DirectoryIdentity::inspect(&home)?.is_none() {
                let staged = crate::agent_home::StagedHome {
                    staging: crate::agent_home::staging_path(
                        &self.config,
                        binding.slot.as_str(),
                        operation,
                    ),
                    target: home,
                };
                if let Err(refusal) = self
                    .mutations
                    .mutation_ledger()?
                    .publish_mutation(permit, move || {
                        expected.require(&staged.staging)?;
                        staged.publish().map(|_| ())
                    })
                    .await?
                {
                    return Ok(Err(refusal));
                }
            } else {
                expected.require(&home)?;
            }
        }
        Ok(Ok(binding))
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
    agent: &layer3_adapter::AgentSlot,
) -> Result<&'a str> {
    match permit.scope() {
        MutationScope::AgentSlot { workspace, slot } if slot == agent.as_str() => Ok(workspace),
        _ => Err(invalid_slot_record()),
    }
}

pub(super) fn slot_home_plan(
    operation: &str,
    request: AgentResourcePlan,
) -> layer3_adapter::AgentHomePlan {
    let mut plan = layer3_adapter::AgentHomePlan {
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

//! Ordered preparation under the supervisor's existing mutation critical section.
use super::agent::receipts::{
    invalid_slot_record, owned_if_present, remove_slot_branch, DirectoryIdentity, SlotBinding,
};
use super::agent_validation::publish_worktree;
use super::Supervisor;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::workspace_removal_paths::{self, Presence};
use crate::workspace_source::trash::{self as workspace_trash, OwnedPath};
use layer3_adapter::wire::v4::{
    AgentResourcePlan, InstallSkillPayload, InstallSkillReceipt, OpenAgentCompletePayload,
    OpenAgentCompleteReceipt, PreparedAgentResources, PurgeAgentSlotPayload, PurgeAgentSlotReceipt,
};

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
        let installed =
            crate::agent_skill_install::install(&self.config, &self.http, &request.install).await?;
        Ok(Ok(InstallSkillReceipt {
            rt_op_id: request.rt_op_id,
            installed,
        }))
    }

    pub(crate) async fn purge_agent_slot_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: PurgeAgentSlotPayload,
    ) -> Fenced<PurgeAgentSlotReceipt> {
        let workspace = slot_workspace(permit, &request.slot)?;
        let binding = SlotBinding::read(&self.config, &request.slot)?;
        if let Some(binding) = &binding {
            binding.require_workspace(workspace)?;
            if request
                .worktree
                .as_ref()
                .is_some_and(|target| target != &binding.worktree)
            {
                return Err(invalid_slot_record());
            }
        } else if let Some(target) = &request.worktree {
            crate::paths::safe_component(&target.workspace, "workspace name")?;
            crate::paths::safe_component(&target.name, "worktree name")?;
            let path =
                crate::worktree::expected_path(&self.config.home, &target.workspace, &target.name);
            if DirectoryIdentity::inspect(&path)?.is_some() {
                return Err(invalid_slot_record());
            }
        }
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        if let Err(refusal) = self.stop_owned_slot(permit, &request.slot).await? {
            return Ok(Err(refusal));
        }
        if let Some(binding) = binding {
            if let Err(refusal) = self
                .trash_slot_artifacts(permit, &request.rt_op_id, binding)
                .await?
            {
                return Ok(Err(refusal));
            }
        } else if DirectoryIdentity::inspect(&self.config.agent_home(request.slot.as_str()))?
            .is_some()
        {
            return Err(invalid_slot_record());
        }
        tracing::info!(
            event = "agent_slot_operation",
            action = "purge",
            boot = self.boot_id,
            slot = request.slot.as_str(),
            rt_op_id = request.rt_op_id,
            live_processes = 0,
        );
        Ok(Ok(PurgeAgentSlotReceipt {
            rt_op_id: request.rt_op_id,
            slot: request.slot,
        }))
    }

    pub(crate) async fn open_agent_complete_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: OpenAgentCompletePayload,
    ) -> Fenced<OpenAgentCompleteReceipt> {
        self.require_preparation().await?;
        self.validate_slot_launch_plan(&request.launch)?;
        let slot = request.resources.agent_id.clone();
        let binding = match self
            .prepare_slot_artifacts(permit, &request.rt_op_id, request.resources)
            .await
        {
            Ok(Ok(binding)) => binding,
            Ok(Err(refusal)) => return Ok(Err(refusal)),
            Err(error) if !error.retryable => {
                if let Some(binding) = SlotBinding::read(&self.config, &slot)?
                    .filter(|binding| binding.operation == request.rt_op_id)
                {
                    if let Err(refusal) = self
                        .trash_slot_artifacts(permit, &request.rt_op_id, binding)
                        .await?
                    {
                        return Ok(Err(refusal));
                    }
                }
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let resources = binding.resources.clone().ok_or_else(invalid_slot_record)?;
        let conversation = match self
            .confirm_slot_process(permit, &request.rt_op_id, &resources, request.launch, None)
            .await
        {
            Ok(Ok(conversation)) => conversation,
            Ok(Err(refusal)) => return Ok(Err(refusal)),
            Err(error) if !error.retryable => {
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
        tracing::info!(
            event = "agent_slot_operation",
            action = "open_complete",
            boot = self.boot_id,
            slot = resources.agent_id.as_str(),
            rt_op_id = request.rt_op_id,
            outcome = "conversation_confirmed",
        );
        let receipt = OpenAgentCompleteReceipt {
            rt_op_id: request.rt_op_id,
            resources,
            conversation_id: conversation,
        };
        self.validate_open_agent_receipt(permit, &receipt).await?;
        Ok(Ok(receipt))
    }

    async fn prepare_slot_artifacts(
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
        let mut binding = match SlotBinding::read(&self.config, &request.agent_id)? {
            Some(binding)
                if binding.operation == operation
                    && binding.workspace == *workspace
                    && binding.worktree == request.worktree =>
            {
                binding
            }
            Some(_) => return Err(invalid_slot_record()),
            None => {
                if DirectoryIdentity::inspect(&home)?.is_some()
                    || DirectoryIdentity::inspect(&worktree)?.is_some()
                {
                    return Err(invalid_slot_record());
                }
                let git = crate::git::GitRunner::new(self.config.allow_local_git);
                let repository = self.config.home.join(&request.worktree.workspace);
                crate::paths::validate_selector(&request.base, "worktree base")?;
                let base_commit =
                    crate::workspace_source::resolve_commit(&repository, &git, &request.base)
                        .await?;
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
                    registration: None,
                    conversation: None,
                    writer: None,
                };
                if let Err(refusal) = self.write_slot_binding(permit, binding.clone()).await? {
                    return Ok(Err(refusal));
                }
                binding
            }
        };
        if binding.registration.is_none() {
            binding = match self.prepare_worktree_stage(permit, binding).await? {
                Ok(binding) => binding,
                Err(refusal) => return Ok(Err(refusal)),
            };
        }
        let config = self.config.clone();
        let checkpoint = binding.clone();
        if let Err(refusal) = self
            .mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                publish_worktree(&config, &checkpoint, &worktree)
            })
            .await?
        {
            return Ok(Err(refusal));
        }
        if binding.home_identity.is_none() {
            let plan = slot_home_plan(operation, request);
            if binding
                .home_adoption
                .as_ref()
                .is_none_or(|adoption| !adoption.populated)
            {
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
                if let Err(refusal) = self.write_slot_binding(permit, claimed.clone()).await? {
                    return Ok(Err(refusal));
                }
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

    async fn trash_slot_artifacts(
        &self,
        permit: &MutationPermit,
        operation: &str,
        binding: SlotBinding,
    ) -> Fenced<()> {
        let config = self.config.clone();
        let operation_id = operation.to_owned();
        let ledger = self.mutations.mutation_ledger()?;
        let isolated = ledger
            .publish_mutation(permit, move || {
                let worktree = crate::worktree::expected_path(
                    &config.home,
                    &binding.worktree.workspace,
                    &binding.worktree.name,
                );
                let home = config.agent_home(binding.slot.as_str());
                let slot_directory = home.parent().expect("agent home has a slot directory");
                let record =
                    SlotBinding::read(&config, &binding.slot)?.ok_or_else(invalid_slot_record)?;
                if record.operation != binding.operation || record.worktree != binding.worktree {
                    return Err(invalid_slot_record());
                }
                let stage = binding.worktree_stage(&config.home)?;
                let worktree =
                    owned_if_present(&config.home, &worktree, binding.worktree_identity)?;
                let stage = binding
                    .worktree_identity
                    .map(|identity| owned_if_present(&config.home, &stage, Some(identity)))
                    .transpose()?
                    .flatten();
                let registration = binding
                    .registration
                    .as_ref()
                    .map(|(path, identity)| owned_if_present(&config.home, path, Some(*identity)))
                    .transpose()?
                    .flatten();
                if let Some(actual) = DirectoryIdentity::inspect(&home)? {
                    if binding.home_identity != Some(actual)
                        && binding
                            .home_adoption
                            .as_ref()
                            .is_none_or(|adoption| adoption.replacement != actual)
                    {
                        return Err(invalid_slot_record());
                    }
                } else if let Some(adoption) = &binding.home_adoption {
                    let stage = crate::agent_home::adoption_stage_path(
                        &config,
                        binding.slot.as_str(),
                        &adoption.operation,
                        adoption.stage_attempt,
                    );
                    owned_if_present(&config.home, &stage, Some(adoption.replacement))?;
                }
                let slot_directory = OwnedPath::capture(&config.home, slot_directory)?;
                for artifact in worktree.into_iter().chain(stage).chain(registration) {
                    workspace_trash::atomic_move_to_trash(&config.home, &artifact, &operation_id)?;
                }
                Ok((binding, slot_directory))
            })
            .await?;
        let (binding, slot_directory) = match isolated {
            Ok(isolated) => isolated,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        remove_slot_branch(&self.config, &binding).await?;
        let config = self.config.clone();
        let operation = operation.to_owned();
        ledger
            .publish_mutation(permit, move || {
                workspace_trash::atomic_move_to_trash(&config.home, &slot_directory, &operation)?;
                Ok(())
            })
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

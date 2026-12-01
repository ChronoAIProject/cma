//! Ordered preparation under the supervisor's existing mutation critical section.
use super::agent::receipts::{
    inspect_staged_worktree, invalid_slot_record, owned_if_present, publish_worktree,
    remove_slot_branch, slot_registration, worktree_stage, DirectoryIdentity, SlotBinding,
};
use super::Supervisor;
use crate::failure::Result;
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::workspace_removal_paths::{self, Presence};
use crate::workspace_source::trash::{self as workspace_trash, OwnedPath};
use layer3_adapter::wire::v4::{
    AgentResourcePlan, InstallSkillPayload, InstallSkillReceipt, OpenAgentCompletePayload,
    OpenAgentCompleteReceipt, PreparedAgentResources, PurgeAgentSlotPayload, PurgeAgentSlotReceipt,
};

impl Supervisor {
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
        started: bool,
        request: OpenAgentCompletePayload,
    ) -> Fenced<OpenAgentCompleteReceipt> {
        self.require_preparation().await?;
        let slot = request.resources.agent_id.clone();
        let binding = match self
            .prepare_slot_artifacts(permit, started, &request.rt_op_id, request.resources)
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
        Ok(Ok(OpenAgentCompleteReceipt {
            rt_op_id: request.rt_op_id,
            resources,
            conversation_id: conversation,
        }))
    }

    async fn prepare_slot_artifacts(
        &self,
        permit: &MutationPermit,
        started: bool,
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
                let binding = SlotBinding {
                    slot: request.agent_id.clone(),
                    workspace: workspace.clone(),
                    worktree: request.worktree.clone(),
                    operation: operation.to_owned(),
                    resources: None,
                    home_identity: None,
                    home_plan_digest: None,
                    home_adoption: None,
                    worktree_identity: None,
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
        if binding.worktree_identity.is_none() {
            let stage = worktree_stage(&self.config.home, operation)?;
            let tree =
                match inspect_staged_worktree(&self.config, &request.worktree, &stage, operation)
                    .await?
                {
                    Some(tree) => tree,
                    None => {
                        crate::worktree::stage_resource(
                            &self.config.home,
                            self.config.allow_local_git,
                            &request.worktree,
                            &request.base,
                            operation,
                            stage,
                        )
                        .await?
                    }
                };
            binding.worktree_identity = DirectoryIdentity::inspect(&tree.path)?;
            let registration =
                slot_registration(&self.config.home, &request.worktree, &tree.path, operation)?
                    .ok_or_else(invalid_slot_record)?;
            let identity =
                DirectoryIdentity::inspect(&registration)?.ok_or_else(invalid_slot_record)?;
            binding.registration = Some((registration, identity));
            binding.resources = Some(PreparedAgentResources {
                agent_id: request.agent_id.clone(),
                worktree_path: worktree.to_string_lossy().into_owned(),
                branch: tree.branch,
                base_commit: tree.base_commit,
                home: home.to_string_lossy().into_owned(),
            });
            if let Err(refusal) = self.write_slot_binding(permit, binding.clone()).await? {
                return Ok(Err(refusal));
            }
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
            if started {
                let config = self.config.clone();
                let slot = binding.slot.clone();
                let operation = operation.to_owned();
                if let Err(refusal) = self
                    .mutations
                    .mutation_ledger()?
                    .publish_mutation(permit, move || {
                        if crate::agent_home::recover_materialization(
                            &config,
                            slot.as_str(),
                            &operation,
                        )?
                        .is_some()
                        {
                            return Err(invalid_slot_record());
                        }
                        Ok(())
                    })
                    .await?
                {
                    return Ok(Err(refusal));
                }
            }
            let staged = crate::agent_home::stage_home(&self.config, &self.http, &plan).await?;
            binding.home_identity = DirectoryIdentity::inspect(&staged.staging)?;
            binding.home_plan_digest = Some(plan.request_sha256);
            if let Err(refusal) = self.write_slot_binding(permit, binding.clone()).await? {
                return Ok(Err(refusal));
            }
        }
        let expected = binding.home_identity.ok_or_else(invalid_slot_record)?;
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
                let mut binding = binding;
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
                let stage = worktree_stage(&config.home, binding.worktree_operation()?)?;
                if binding.worktree_identity.is_none() {
                    if let Some(registration) = slot_registration(
                        &config.home,
                        &binding.worktree,
                        &stage,
                        binding.worktree_operation()?,
                    )? {
                        binding.worktree_identity = DirectoryIdentity::inspect(&stage)?;
                        let identity = DirectoryIdentity::inspect(&registration)?
                            .ok_or_else(invalid_slot_record)?;
                        binding.registration = Some((registration, identity));
                        binding.write(&config)?;
                    }
                }
                let worktree =
                    owned_if_present(&config.home, &worktree, binding.worktree_identity)?;
                let stage = owned_if_present(&config.home, &stage, binding.worktree_identity)?;
                let registration = binding
                    .registration
                    .as_ref()
                    .map(|(path, identity)| owned_if_present(&config.home, path, Some(*identity)))
                    .transpose()?
                    .flatten();
                if let Some(identity) = binding.home_identity {
                    if let Some(actual) = DirectoryIdentity::inspect(&home)? {
                        if actual != identity
                            && binding
                                .home_adoption
                                .as_ref()
                                .is_none_or(|adoption| adoption.replacement != actual)
                        {
                            return Err(invalid_slot_record());
                        }
                    } else {
                        let stage = crate::agent_home::staging_path(
                            &config,
                            binding.slot.as_str(),
                            &binding.operation,
                        );
                        if DirectoryIdentity::inspect(&stage)?.is_some() {
                            identity.require(&stage)?;
                        }
                    }
                } else if DirectoryIdentity::inspect(&home)?.is_some() {
                    return Err(invalid_slot_record());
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

use std::path::Path;

use layer3_adapter::agent_capacity_recovery::{
    CapacityRecoveryError, CapacityRecoveryNativeProof, CapacityRecoveryRequest,
};
use layer3_adapter::wire::v4::{
    PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt, ReopenAgent,
};
use layer3_adapter::AgentSlot;

use super::agent::receipts::{invalid_slot_record, DirectoryIdentity, HomeAdoption, SlotBinding};
use super::agent::slot_v4::finality;
use super::agent_resources::{slot_home_plan, slot_workspace};
use super::Supervisor;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::workspace_removal_paths::{self, Presence};

impl Supervisor {
    /// Establish prior writer absence before a retained batch starts its new
    /// bridges. Proving this inside an individual reopen would race its siblings.
    pub(crate) async fn clear_prior_batch_slot_writers(
        &self,
        permit: &MutationPermit,
        agents: &[ReopenAgent],
    ) -> Fenced<()> {
        if !matches!(permit.scope(), MutationScope::Sandbox) {
            return Err(invalid_slot_record());
        }
        let mut prior = Vec::new();
        for agent in agents {
            let Some(binding) = SlotBinding::read(&self.config, &agent.agent_id)? else {
                continue;
            };
            if binding
                .writer
                .as_ref()
                .is_some_and(|writer| writer.boot != self.boot_id)
                && binding.conversation.as_ref() == Some(&agent.conversation_id)
                && binding.resources.as_ref().is_some_and(|resources| {
                    resources.home == agent.home && resources.worktree_path == agent.cwd
                })
            {
                prior.push(binding);
            }
        }
        if prior.is_empty() {
            return Ok(Ok(()));
        }
        self.writer_boundary
            .require_no_writers()
            .map_err(finality)?;
        let config = self.config.clone();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                for mut binding in prior {
                    let current = SlotBinding::read(&config, &binding.slot)?
                        .ok_or_else(invalid_slot_record)?;
                    if current.writer != binding.writer {
                        return Err(invalid_slot_record());
                    }
                    binding.writer = None;
                    binding.write(&config)?;
                }
                Ok(())
            })
            .await
    }

    pub(crate) async fn prepare_agent_resources_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: PrepareAgentResourcesPayload,
    ) -> Fenced<PrepareAgentResourcesReceipt> {
        let slot = request.resources.agent_id.clone();
        let workspace = slot_workspace(permit, &slot)?;
        let mut binding =
            SlotBinding::read(&self.config, &slot)?.ok_or_else(invalid_slot_record)?;
        binding.require_workspace(workspace)?;
        if binding.worktree != request.resources.worktree
            || binding.conversation.as_ref() != Some(&request.conversation_id)
            || workspace_removal_paths::inspect_live(
                &self.config.home,
                workspace,
                &binding.worktree.workspace,
            )? != Presence::Original
        {
            return Err(invalid_slot_record());
        }
        let resources = binding.resources.clone().ok_or_else(invalid_slot_record)?;
        binding
            .worktree_identity
            .ok_or_else(invalid_slot_record)?
            .require(Path::new(&resources.worktree_path))?;
        let observed_home = DirectoryIdentity::inspect(Path::new(&resources.home))?
            .ok_or_else(invalid_slot_record)?;
        if binding.home_identity != Some(observed_home)
            && binding
                .home_adoption
                .as_ref()
                .is_none_or(|adoption| adoption.replacement != observed_home)
        {
            return Err(invalid_slot_record());
        }
        let plan = slot_home_plan(&request.rt_op_id, request.resources);
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        self.install_credential(&layer3_adapter::CredentialFrame {
            operation_id: request.rt_op_id.clone(),
            value: request.credential.value,
            custody_generation: request.credential.custody_generation,
            github_route: request.credential.github_route,
        })
        .await?;
        if binding.home_adoption.is_none()
            && binding.home_plan_digest.as_ref() == Some(&plan.request_sha256)
        {
            let process = self
                .agents
                .read()
                .await
                .get(&slot)
                .and_then(|agent| agent.slot.clone());
            if let Some(process) = process.filter(|process| {
                process.accepting_attachments()
                    && process.launch.program == request.launch.program
                    && process.launch.args == request.launch.args
                    && process.launch.env == request.launch.env
                    && binding.writer.as_ref().is_some_and(|writer| {
                        writer.boot == self.boot_id
                            && writer.operation == process.launch.operation_id
                    })
            }) {
                let conversation = process.confirm(Some(&request.conversation_id)).await?;
                let config = self.config.clone();
                let operation = request.rt_op_id;
                return self
                    .mutations
                    .mutation_ledger()?
                    .publish_mutation(permit, move || {
                        binding.operation = operation.clone();
                        binding.write(&config)?;
                        process.publish_operation(operation.clone());
                        Ok(PrepareAgentResourcesReceipt {
                            rt_op_id: operation,
                            resources,
                            conversation_id: conversation,
                        })
                    })
                    .await;
            }
        }
        if binding.operation != request.rt_op_id {
            match &binding.home_adoption {
                Some(adoption)
                    if adoption.operation != request.rt_op_id
                        || adoption.plan_digest != plan.request_sha256 =>
                {
                    return Err(invalid_slot_record());
                }
                Some(_) => {}
                None => {
                    if let Err(refusal) = self.check_slot_publication(permit).await? {
                        return Ok(Err(refusal));
                    }
                    if let Err(refusal) = self.stop_owned_slot(permit, &slot).await? {
                        return Ok(Err(refusal));
                    }
                    binding.writer = None;
                    let stage =
                        crate::agent_home::stage_home_plan(&self.config, &self.http, &plan, true)
                            .await?;
                    crate::conversation::stage_retained(
                        &stage.target,
                        &stage.staging,
                        &request.conversation_id.0,
                    )?;
                    binding.home_adoption = Some(HomeAdoption {
                        operation: request.rt_op_id.clone(),
                        replacement: DirectoryIdentity::inspect(&stage.staging)?
                            .ok_or_else(invalid_slot_record)?,
                        plan_digest: plan.request_sha256,
                    });
                    if let Err(refusal) = self.write_slot_binding(permit, binding.clone()).await? {
                        return Ok(Err(refusal));
                    }
                }
            }
            let config = self.config.clone();
            if let Err(refusal) = self
                .mutations
                .mutation_ledger()?
                .publish_mutation(permit, move || binding.publish_home_adoption(&config))
                .await?
            {
                return Ok(Err(refusal));
            }
        }
        let conversation = match self
            .confirm_slot_process(
                permit,
                &request.rt_op_id,
                &resources,
                request.launch,
                Some(&request.conversation_id),
            )
            .await?
        {
            Ok(conversation) => conversation,
            Err(refusal) => return Ok(Err(refusal)),
        };
        Ok(Ok(PrepareAgentResourcesReceipt {
            rt_op_id: request.rt_op_id,
            resources,
            conversation_id: conversation,
        }))
    }

    pub(crate) async fn capacity_recovery(
        &self,
        request: CapacityRecoveryRequest,
    ) -> Result<CapacityRecoveryNativeProof> {
        if !self.config.capacity_recovery_enabled {
            return Err(capacity_error(CapacityRecoveryError::Unsupported));
        }
        request
            .validate()
            .map_err(|_| identity("capacity recovery request is invalid"))?;
        self.require_credentialed().await?;
        let target = &request.target;
        let home_identity = self
            .config
            .home_identity
            .as_deref()
            .ok_or_else(|| identity("runtime has no durable home identity"))?;
        if target.sandbox_id != self.config.sandbox_id
            || target.boot_id != self.boot_id
            || target.provision_generation != self.config.generation
            || target.home_identity != home_identity
        {
            return Err(identity("capacity recovery runtime identity changed"));
        }
        let agent_id = AgentSlot::new(&target.agent_id);
        let agents = self.agents.read().await;
        let process = agents
            .get(&agent_id)
            .ok_or_else(|| unavailable("capacity recovery Agent process is not live"))?;
        let launch = &process.launch;
        if launch.agent_id != agent_id
            || launch.operation_id != target.original_open_operation
            || launch.request_sha256 != target.original_open_sha256
            || launch.home != self.config.agent_home(agent_id.as_str()).to_string_lossy()
        {
            return Err(identity("capacity recovery open identity changed"));
        }
        process
            .bridge
            .reserve_capacity_recovery(&request.challenge, request.writer_fence)
            .await
            .map_err(capacity_error)?;
        process
            .bridge
            .capacity_recovery_proof(&request, launch.cwd.clone())
            .await
            .map_err(capacity_error)
    }
}

fn identity(detail: &str) -> RuntimeError {
    RuntimeError::rejected("capacity_recovery_identity", detail)
}

fn unavailable(detail: &str) -> RuntimeError {
    RuntimeError::unavailable("capacity_recovery_unavailable", detail)
}

fn capacity_error(error: CapacityRecoveryError) -> RuntimeError {
    match error {
        CapacityRecoveryError::Unsupported => RuntimeError::rejected(
            "capacity_recovery_unsupported",
            "native recovery is unsupported",
        ),
        CapacityRecoveryError::Unavailable => unavailable("native recovery is unavailable"),
        CapacityRecoveryError::IdentityConflict => identity("native recovery identity changed"),
        CapacityRecoveryError::StateUnconfirmed => {
            RuntimeError::rejected("capacity_recovery_state", "native state is unconfirmed")
        }
        CapacityRecoveryError::OutputUnconfirmed => {
            RuntimeError::rejected("capacity_recovery_output", "retained output is unconfirmed")
        }
    }
}

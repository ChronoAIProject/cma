use cma_runtime::agent_slot_rules::{
    prior_writer_preflight, requires_prior_writer_clear, retained_conversation_matches,
    retained_launch_matches, SlotResourceIdentity, WriterPreflight,
};
use cma_runtime_wire::agent_capacity_recovery::{
    CapacityRecoveryError, CapacityRecoveryNativeProof, CapacityRecoveryRequest,
};
use cma_runtime_wire::wire::v4::{
    PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt, ReopenAgent,
};

use super::agent::receipts::{invalid_slot_record, DirectoryIdentity, HomeAdoption, SlotBinding};
use super::agent::slot_v4::finality;
use super::agent_resources::{slot_home_plan, slot_workspace};
use super::Supervisor;
use crate::agent_home::StagedHome;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::workspace_removal_paths::{self, Presence};
use cma_runtime_wire::agent::{AgentHomePlan, AgentSlot};
use std::collections::BTreeMap;
use std::path::Path;

impl Supervisor {
    /// Prove prior writer absence before any sibling launches. Return binding
    /// faults per slot so the batch can continue with independently valid slots.
    pub(crate) async fn clear_prior_batch_slot_writers(
        &self,
        permit: &MutationPermit,
        agents: &[ReopenAgent],
    ) -> Fenced<BTreeMap<AgentSlot, RuntimeError>> {
        if !matches!(permit.scope(), MutationScope::Sandbox) {
            return Err(invalid_slot_record());
        }
        let mut prior = Vec::new();
        let mut faults = BTreeMap::new();
        for agent in agents {
            let binding = SlotBinding::read(&self.config, &agent.agent_id);
            match binding {
                Ok(Some(binding)) if matches_retained_plan(&self.config, &binding, agent) => {
                    if requires_prior_writer_clear(
                        binding.writer.as_ref().map(|writer| writer.boot.as_str()),
                        &self.boot_id,
                    ) {
                        prior.push(binding);
                    }
                }
                _ => {
                    faults.insert(agent.agent_id.clone(), invalid_slot_record());
                }
            }
        }
        let fresh_namespace = !prior.is_empty() && self.writer_boundary.began_pid_namespace();
        match prior_writer_preflight(prior.len(), fresh_namespace) {
            WriterPreflight::ReturnFaults => return Ok(Ok(faults)),
            WriterPreflight::RequireBoundary => self
                .writer_boundary
                .require_no_writers_with_desktop(self.desktop_process.as_ref())
                .map_err(finality)?,
            WriterPreflight::Publish => {}
        }
        let config = self.config.clone();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut to_clear = Vec::with_capacity(prior.len());
                for previous in prior {
                    match SlotBinding::read(&config, &previous.slot) {
                        Ok(Some(mut current)) if current.same_writer_lineage(&previous) => {
                            current.writer = None;
                            to_clear.push(current);
                        }
                        _ => {
                            faults.insert(previous.slot, invalid_slot_record());
                        }
                    }
                }
                super::batch_v4::write_slot_bindings_batch(&config, to_clear, &mut faults);
                Ok(faults)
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
            .require(&self.config.home, Path::new(&resources.worktree_path))?;
        let observed_home =
            DirectoryIdentity::inspect(&self.config.home, Path::new(&resources.home))?
                .ok_or_else(invalid_slot_record)?;
        if !binding
            .home_identity
            .is_some_and(|saved| saved.matches_observed(Some(observed_home)))
            && binding
                .home_adoption
                .as_ref()
                .is_none_or(|adoption| !adoption.replacement.matches_observed(Some(observed_home)))
        {
            return Err(invalid_slot_record());
        }
        let plan = slot_home_plan(&request.rt_op_id, request.resources);
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        self.install_credential(&request.rt_op_id, &request.credential)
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
                            output_stream_id: process.bridge.retained_output.stream_id(),
                        })
                    })
                    .await;
            }
        }
        if binding.operation != request.rt_op_id {
            if binding.home_adoption.as_ref().is_some_and(|adoption| {
                adoption.operation != request.rt_op_id
                    || adoption.plan_digest != plan.request_sha256
            }) {
                return Err(invalid_slot_record());
            }
            if binding
                .home_adoption
                .as_ref()
                .is_none_or(|adoption| !adoption.populated)
            {
                if let Err(refusal) = self.stop_owned_slot(permit, &slot).await? {
                    return Ok(Err(refusal));
                }
                binding.writer = None;
                let (mut staged_binding, stage) = match self
                    .reserve_slot_home_stage(permit, binding, &plan, true)
                    .await?
                {
                    Ok(reserved) => reserved,
                    Err(refusal) => return Ok(Err(refusal)),
                };
                crate::agent_home::populate_home_stage(&self.config, &self.http, &plan, &stage)
                    .await?;
                crate::conversation::stage_retained(
                    &stage.target,
                    &stage.staging,
                    &request.conversation_id.0,
                )?;
                let adoption = staged_binding
                    .home_adoption
                    .as_mut()
                    .ok_or_else(invalid_slot_record)?;
                adoption
                    .replacement
                    .require(&self.config.home, &stage.staging)?;
                adoption.populated = true;
                if let Err(refusal) = self
                    .write_slot_binding(permit, staged_binding.clone())
                    .await?
                {
                    return Ok(Err(refusal));
                }
                binding = staged_binding;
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
                super::agent_process::SlotSpawnMode::ClaimWriter,
            )
            .await?
        {
            Ok((conversation, _, _)) => conversation,
            Err(refusal) => return Ok(Err(refusal)),
        };
        Ok(Ok(PrepareAgentResourcesReceipt {
            rt_op_id: request.rt_op_id,
            resources,
            conversation_id: conversation,
            output_stream_id: self
                .bridge(slot.as_str())
                .await
                .ok_or_else(invalid_slot_record)?
                .retained_output
                .stream_id(),
        }))
    }

    pub(in crate::supervisor) async fn reserve_slot_home_stage(
        &self,
        permit: &MutationPermit,
        mut binding: SlotBinding,
        plan: &AgentHomePlan,
        replacing: bool,
    ) -> Fenced<(SlotBinding, StagedHome)> {
        let config = self.config.clone();
        let plan = plan.clone();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                if let Some(previous) = &binding.home_adoption {
                    if previous.operation != plan.operation_id
                        || previous.plan_digest != plan.request_sha256
                        || previous.populated
                    {
                        return Err(invalid_slot_record());
                    }
                    let old_path = crate::agent_home::adoption_stage_path(
                        &config,
                        binding.slot.as_str(),
                        &previous.operation,
                        previous.stage_attempt,
                    );
                    if let Some(owned) = super::agent::receipts::owned_if_present(
                        &config.home,
                        &old_path,
                        Some(previous.replacement),
                    )? {
                        crate::workspace_source::trash::atomic_move_to_trash(
                            &config.home,
                            &owned,
                            &previous.operation,
                        )?;
                    }
                }
                let (stage, stage_attempt) =
                    crate::agent_home::create_home_stage(&config, &plan, replacing)?;
                binding.home_adoption = Some(HomeAdoption {
                    operation: plan.operation_id,
                    replacement: DirectoryIdentity::inspect(&config.home, &stage.staging)?
                        .ok_or_else(invalid_slot_record)?,
                    plan_digest: plan.request_sha256,
                    populated: false,
                    stage_attempt,
                });
                binding.write(&config)?;
                Ok((binding, stage))
            })
            .await
    }

    pub(crate) async fn capacity_recovery(
        &self,
        request: CapacityRecoveryRequest,
    ) -> Result<CapacityRecoveryNativeProof> {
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

pub(in crate::supervisor) fn matches_retained_plan(
    config: &crate::config::RuntimeConfig,
    binding: &SlotBinding,
    agent: &ReopenAgent,
) -> bool {
    retained_conversation_matches(
        binding.home_adoption.as_ref(),
        binding
            .conversation
            .as_ref()
            .map(|conversation| conversation.0.as_str()),
        agent.conversation_id.0.as_str(),
    ) && binding.resources.as_ref().is_some_and(|resources| {
        retained_launch_matches(
            SlotResourceIdentity {
                id: resources.agent_id.as_str(),
                home: &resources.home,
                worktree: &resources.worktree_path,
            },
            SlotResourceIdentity {
                id: agent.agent_id.as_str(),
                home: &agent.home,
                worktree: &agent.cwd,
            },
        ) && matches!(
            workspace_removal_paths::inspect_live(
                &config.home,
                &binding.workspace,
                &binding.worktree.workspace
            ),
            Ok(Presence::Original)
        ) && binding.home_identity.is_some_and(|identity| {
            identity
                .require(&config.home, Path::new(&agent.home))
                .is_ok()
        }) && binding.worktree_identity.is_some_and(|identity| {
            identity
                .require(&config.home, Path::new(&agent.cwd))
                .is_ok()
        })
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::mutation_ledger::{Descendants, Mutation, MutationLifetime};
    use cma_runtime_wire::wire::v4::AgentProcessPlan;

    #[tokio::test]
    async fn batch_writer_preflight_retries_and_isolates_a_malformed_slot_in_either_order() {
        use super::super::agent::receipts::SlotWriter;

        let fixture = Supervisor::opened_slot_fixture().await;
        let supervisor = &fixture.supervisor;
        let opened = fixture.opened().await.receipt;
        fixture.stop(2).await;
        let config = &supervisor.config;
        let healthy = ReopenAgent {
            agent_id: opened.resources.agent_id,
            conversation_id: opened.conversation_id,
            cwd: opened.resources.worktree_path,
            home: opened.resources.home,
            launch: AgentProcessPlan {
                program: "/bin/false".into(),
                args: vec![],
                env: Default::default(),
            },
        };
        let mut broken = healthy.clone();
        broken.agent_id = AgentSlot::new("broken");
        let bad_home = config.agent_home(broken.agent_id.as_str());
        let bad_dir = bad_home.parent().unwrap();
        std::fs::create_dir(bad_dir).unwrap();
        let bad_record = bad_dir.join("slot.json");
        std::fs::write(&bad_record, b"invalid").unwrap();

        let mut original = SlotBinding::read(config, &healthy.agent_id)
            .unwrap()
            .unwrap();
        original.writer = Some(SlotWriter {
            boot: "f".repeat(32),
            operation: original.operation.clone(),
        });
        original.write(config).unwrap();
        let mut changed = original.clone();
        changed.home_plan_digest = Some("e".repeat(64));
        assert!(!changed.same_writer_lineage(&original));
        assert!(original.same_writer_lineage(&original));

        let ledger = supervisor.mutations.mutation_ledger().unwrap();
        let permit = ledger
            .admit_mutation(
                3,
                Mutation {
                    scope: MutationScope::Sandbox,
                    action: "restore_and_reopen_batch",
                    rt_op_id: "c".repeat(64),
                    originating_fence: 3,
                    fingerprint: [0; 32],
                    descendants: Descendants::Preserve,
                    lifetime: MutationLifetime::Runtime {
                        boot_id: supervisor.boot_id().into(),
                    },
                    historical_workspace: None,
                    historical_worktree: None,
                },
            )
            .await
            .unwrap()
            .unwrap();
        ledger.begin_mutation(&permit).await.unwrap().unwrap();
        original.writer = None;
        for agents in [
            vec![broken.clone(), healthy.clone()],
            vec![healthy.clone(), broken.clone()],
        ] {
            let faults = supervisor
                .clear_prior_batch_slot_writers(&permit, &agents)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(faults.len(), 1);
            assert_eq!(faults[&broken.agent_id].code, "agent_slot_identity_changed");
            let observed = SlotBinding::read(config, &healthy.agent_id)
                .unwrap()
                .unwrap();
            assert_eq!(
                serde_json::to_value(observed).unwrap(),
                serde_json::to_value(&original).unwrap()
            );
            assert_eq!(std::fs::read(&bad_record).unwrap(), b"invalid");
        }
    }
}

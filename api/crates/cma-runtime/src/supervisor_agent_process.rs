use cma_runtime_wire::wire::v4::{
    AgentProcessPlan, OpenAgentCompleteReceipt, PreparedAgentResources, RestartAgentPayload,
    RestartAgentReceipt, StopAgentPayload, StopAgentReceipt,
};

use super::agent::receipts::{
    invalid_slot_record, slot_record_io, slot_registration, DirectoryIdentity, SlotBinding,
    SlotWriter,
};
use super::agent::slot_v4::SlotProcess;
#[cfg(target_os = "linux")]
use super::agent::slot_v4::{finality, SlotCustody};
use super::agent_resources::slot_workspace;
use super::{AgentProcess, Supervisor};
use crate::bridge::Bridge;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
#[cfg(target_os = "linux")]
use crate::writer_process::slot_process_group::{SlotCgroup, SlotProcessGroup};
use cma_runtime::slot_process_plan::{
    slot_branch_marker, slot_early_writer, slot_incarnation, slot_launch_environment,
    slot_preparation_cleanup, slot_receipt_operation, slot_receipt_resources,
    slot_registration_fallback, slot_registration_path, slot_restart_effects, slot_spawn_directory,
    slot_spawn_releases_writer, slot_stop_receipt, slot_stop_scope, slot_worktree_evidence,
    slot_worktree_name, slot_writer_plan, slot_writer_view, AgentRestartEffect, AgentStopScope,
    SlotReceiptResources, SlotWriterPlan, SlotWriterView,
};
#[cfg(target_os = "linux")]
use cma_runtime::slot_process_plan::{slot_spawn_custody, SlotSpawnCustody};
use cma_runtime_wire::agent::{AgentHomePlan, AgentLaunch, AgentSlot};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

pub(crate) enum SlotSpawnMode {
    FreshHome(AgentHomePlan),
    ClaimWriter,
    PreclaimedWriter,
}

impl Supervisor {
    pub(crate) fn validate_slot_launch_plan(&self, plan: &AgentProcessPlan) -> Result<()> {
        super::agent::validate_program(&plan.program, &plan.args)?;
        self.process_environment(&plan.env).map(drop)
    }

    // formal: core — Apply the checked Home and browser environment overlay. | slot_process_plan::slot_launch_environment
    pub(in crate::supervisor) fn launch_environment(
        &self,
        launch: &AgentLaunch,
    ) -> Result<BTreeMap<String, String>> {
        let mut environment = self.process_environment(&launch.env)?;
        let browser =
            crate::browser::directory(&self.config, &self.boot_id, launch.agent_id.as_str())
                .join("browser.sock")
                .to_string_lossy()
                .into_owned();
        let overlay = slot_launch_environment(launch.home.clone(), browser);
        environment.insert(overlay.home.0.into(), overlay.home.1);
        environment.insert(overlay.browser.0.into(), overlay.browser.1);
        Ok(environment)
    }

    // formal: core — Reject IDs outside the checked fixed-width lowercase format. | slot_process_plan::slot_incarnation
    pub(crate) fn validate_retained_worktree_incarnation(incarnation_id: &str) -> Result<()> {
        if !slot_incarnation(incarnation_id.as_bytes()) {
            return Err(RuntimeError::rejected(
                "worktree_incarnation_unconfirmed",
                "the tombstone does not name a retained Worktree operation",
            ));
        }
        Ok(())
    }

    // formal: core — Format the checked marker prefix and exact operation. | slot_process_plan::slot_branch_marker
    pub(crate) fn slot_branch_marker(operation: &str) -> String {
        let marker = slot_branch_marker(operation);
        format!("{}{}", marker.prefix, marker.operation)
    }

    // formal: core — Read the reflog and compare the exact trimmed record. | filesystem_rules::descriptor_file_version_matches
    pub(crate) async fn matches_slot_branch(
        git: &crate::git::GitRunner,
        repository: &Path,
        reference: &str,
        operation: &str,
        base_commit: &str,
    ) -> Result<bool> {
        let expected = format!("{base_commit} {}", Self::slot_branch_marker(operation));
        let observed = git
            .checked(
                repository,
                ["reflog", "show", "-1", "--format=%H %gs", reference],
                "verify the slot branch",
            )
            .await?;
        Ok(
            cma_runtime::filesystem_rules::descriptor_file_version_matches(
                observed.stdout.trim().as_bytes(),
                expected.as_bytes(),
            ),
        )
    }

    pub(crate) fn matches_retained_worktree(
        home: &Path,
        workspace: &str,
        name: &str,
        incarnation_id: &str,
    ) -> Result<bool> {
        let tree = crate::worktree::expected_path(home, workspace, name);
        if !crate::agent_home::existing_parents_are_directories(home, &tree)? {
            return Ok(false);
        }
        let identity = DirectoryIdentity::inspect(home, &tree)?.ok_or_else(invalid_slot_record)?;
        let root = home.join(".cma/agents");
        let unconfirmed = || {
            RuntimeError::rejected(
                "worktree_incarnation_unconfirmed",
                "the current Worktree lacks exact retained incarnation evidence",
            )
        };
        if !crate::agent_home::existing_parents_are_directories(home, &root)? {
            return Err(unconfirmed());
        }
        let mut outcome = None;
        for entry in std::fs::read_dir(&root).map_err(slot_record_io)? {
            let entry = entry.map_err(slot_record_io)?;
            let name_on_disk = entry.file_name();
            let slot = name_on_disk.to_str().ok_or_else(unconfirmed)?;
            let slot = AgentSlot::new(slot);
            let Some(binding) =
                SlotBinding::read_record(home, &slot, &entry.path().join("slot.json"))?
            else {
                continue;
            };
            if !slot_worktree_name(
                binding.worktree.workspace.as_bytes(),
                binding.worktree.name.as_bytes(),
                workspace.as_bytes(),
                name.as_bytes(),
            ) || !binding
                .worktree_identity
                .is_some_and(|saved| saved.matches_observed(Some(identity)))
            {
                continue;
            }
            let operation = binding.worktree_operation()?;
            let (registration, identity) = binding.registration.as_ref().ok_or_else(unconfirmed)?;
            identity.require(home, registration)?;
            let observed = slot_registration(home, &binding.worktree, &tree, operation)?;
            let observed_parts = observed.as_deref().map(crate::paths::path_parts);
            if !slot_registration_path(
                observed_parts.as_deref(),
                &crate::paths::path_parts(registration),
            ) {
                return Err(unconfirmed());
            }
            outcome = Some(
                slot_worktree_evidence(outcome, operation.as_bytes(), incarnation_id.as_bytes())
                    .map_err(|()| unconfirmed())?,
            );
        }
        outcome.ok_or_else(unconfirmed)
    }

    // formal: core — Apply the checked scope gate, then project the original receipt after stopping. | slot_process_plan::slot_stop_scope
    pub(crate) async fn stop_agent_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: StopAgentPayload,
    ) -> Fenced<StopAgentReceipt> {
        let scope = match permit.scope() {
            MutationScope::Sandbox => AgentStopScope::Sandbox,
            MutationScope::Credential => AgentStopScope::Credential,
            MutationScope::AgentSlot { .. } => AgentStopScope::AgentSlot,
            MutationScope::Workspace { .. } => AgentStopScope::Workspace,
        };
        if !slot_stop_scope(scope) {
            return Err(invalid_slot_record());
        }
        if let Err(refusal) = self.stop_owned_slot(permit, &request.slot).await? {
            return Ok(Err(refusal));
        }
        tracing::info!(
            event = "agent_slot_operation",
            action = "stop",
            boot = self.boot_id,
            slot = request.slot.as_str(),
            rt_op_id = request.rt_op_id,
            live_processes = 0,
        );
        let receipt = slot_stop_receipt(request.rt_op_id, request.slot);
        Ok(Ok(StopAgentReceipt {
            rt_op_id: receipt.operation,
            slot: receipt.slot,
            live_processes: receipt.live_processes,
        }))
    }

    // formal: core — Apply the checked stop and reopen order and carry the resulting receipt. | slot_process_plan::slot_restart_effects
    pub(crate) async fn restart_agent_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: RestartAgentPayload,
    ) -> Fenced<RestartAgentReceipt> {
        let slot = request.agent.agent_id.clone();
        let dormant = self.dormant_slots.read().await.contains_key(&slot);
        for effect in slot_restart_effects(dormant, slot, request.rt_op_id, request.agent) {
            match effect {
                AgentRestartEffect::Stop(slot) => {
                    if let Err(refusal) = self.stop_owned_slot(permit, &slot).await? {
                        return Ok(Err(refusal));
                    }
                }
                AgentRestartEffect::Reopen(operation, launch) => {
                    let reopened = self
                        .reopen_slot(permit, &operation, launch, SlotSpawnMode::ClaimWriter)
                        .await?;
                    return Ok(reopened.map(|reopened| RestartAgentReceipt {
                        rt_op_id: operation,
                        reopened,
                    }));
                }
                AgentRestartEffect::Done => break,
            }
        }
        unreachable!("the restart plan always reopens")
    }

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
        let operation = receipt.rt_op_id.as_bytes();
        if !slot_receipt_operation(Some(binding.operation.as_bytes()), operation)
            || !slot_receipt_resources(
                binding.resources.as_ref().map(receipt_resources),
                receipt_resources(resources),
            )
            || !slot_receipt_operation(
                binding.conversation.as_ref().map(|id| id.0.as_bytes()),
                receipt.conversation_id.0.as_bytes(),
            )
            || !slot_writer_view(
                binding.writer.as_ref().map(writer_view),
                self.boot_id.as_str(),
                operation,
            )
        {
            return Err(not_live());
        }
        let agents = self.agents.read().await;
        let process = agents
            .get(&resources.agent_id)
            .and_then(|process| process.slot.as_ref())
            .ok_or_else(not_live)?;
        let launch_key = process.attachment_launch_key(&receipt.rt_op_id);
        if !slot_receipt_operation(launch_key.as_deref().map(str::as_bytes), operation)
            || !process.confirms_conversation(&receipt.conversation_id)
        {
            return Err(not_live());
        }
        Ok(())
    }

    /// Serialize the short prior-boot absence check, launch validation, spawn,
    /// and `agents` registration window under `worktree_gate -> spawn_slot_gate`
    /// so concurrent opens and restarts enforce `MAX_AGENT_SLOTS` and unique
    /// worktrees atomically and prior-boot writer absence scans cannot race
    /// with a sibling slot's transient Git child, without holding any lock
    /// across ACP/MCP startup confirmation.
    // formal: core — Apply exact preclaim or prior boot inspection before spawning and registering. | slot_process_plan::slot_writer_plan
    pub(in crate::supervisor) async fn spawn_and_register_slot_process(
        &self,
        permit: &MutationPermit,
        operation: &str,
        resources: &PreparedAgentResources,
        plan: AgentProcessPlan,
        spawn_mode: SlotSpawnMode,
    ) -> Fenced<Arc<SlotProcess>> {
        let _worktree = self.worktree_gate.lock().await;
        let _spawn = self.spawn_slot_gate.lock().await;
        let binding = SlotBinding::read(&self.config, &resources.agent_id)?
            .ok_or_else(invalid_slot_record)?;
        match slot_writer_plan(
            matches!(spawn_mode, SlotSpawnMode::PreclaimedWriter),
            binding.writer.as_ref().map(writer_view),
            self.boot_id.as_str(),
            operation.as_bytes(),
        ) {
            SlotWriterPlan::Proceed => (),
            SlotWriterPlan::AuditPriorBoot(prior) => self.require_prior_writer_absence(prior)?,
            SlotWriterPlan::Refuse => return Err(invalid_slot_record()),
        }
        let process = match self
            .start_slot_process_inner(
                permit, binding, operation, resources, plan, spawn_mode, true,
            )
            .await?
        {
            Ok(process) => Arc::new(process),
            Err(refusal) => return Ok(Err(refusal)),
        };
        self.register_slot_process(&resources.agent_id, process.clone())
            .await;
        Ok(Ok(process))
    }

    /// Early-spawn path for a fresh open while the caller already holds `worktree_gate`
    /// (preserving `worktree_gate -> spawn_slot_gate` lock ordering) and spawns the
    /// bridge with `current_dir = home` before the worktree finishes staging.
    // formal: core — Refuse an existing writer before a Fresh Home spawn. | slot_process_plan::slot_early_writer
    pub(in crate::supervisor) async fn spawn_and_register_early_slot_process(
        &self,
        permit: &MutationPermit,
        operation: &str,
        resources: &PreparedAgentResources,
        plan: AgentProcessPlan,
        home_plan: AgentHomePlan,
        _worktree: &tokio::sync::MutexGuard<'_, ()>,
    ) -> Fenced<Arc<SlotProcess>> {
        let _spawn = self.spawn_slot_gate.lock().await;
        let binding = SlotBinding::read(&self.config, &resources.agent_id)?
            .ok_or_else(invalid_slot_record)?;
        if !slot_early_writer(&binding.writer) {
            return Err(invalid_slot_record());
        }
        let process = match self
            .start_slot_process_inner(
                permit,
                binding,
                operation,
                resources,
                plan,
                SlotSpawnMode::FreshHome(home_plan),
                false,
            )
            .await?
        {
            Ok(process) => Arc::new(process),
            Err(refusal) => return Ok(Err(refusal)),
        };
        self.register_slot_process(&resources.agent_id, process.clone())
            .await;
        Ok(Ok(process))
    }

    pub(in crate::supervisor) async fn register_slot_process(
        &self,
        agent_id: &AgentSlot,
        process: Arc<SlotProcess>,
    ) {
        let mut agents = self.agents.write().await;
        agents.insert(
            agent_id.clone(),
            AgentProcess {
                launch: process.launch.clone(),
                bridge: process.bridge.clone(),
                slot: Some(process),
                prepared_probe_fence: std::sync::atomic::AtomicU64::new(0),
            },
        );
        self.dormant_slots.write().await.remove(agent_id);
    }

    // formal: core — Release an unspawned claim on the checked native error observation. | slot_process_plan::slot_spawn_releases_writer
    pub(super) async fn refuse_slot_spawn(
        &self,
        permit: &MutationPermit,
        binding: &SlotBinding,
        error: std::io::Error,
    ) -> Fenced<SlotProcess> {
        let failure = RuntimeError::unavailable("agent_spawn_failed", error.to_string());
        if slot_spawn_releases_writer(error.raw_os_error()) {
            if let Err(refusal) = self.clear_unspawned_writer(permit, binding).await? {
                return Ok(Err(refusal));
            }
        }
        Err(failure)
    }

    pub(in crate::supervisor) async fn clear_unspawned_writer(
        &self,
        permit: &MutationPermit,
        binding: &SlotBinding,
    ) -> Fenced<()> {
        let config = self.config.clone();
        let binding = binding.clone();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut current =
                    SlotBinding::read(&config, &binding.slot)?.ok_or_else(invalid_slot_record)?;
                let mut expected = binding;
                if let Some(observed) =
                    slot_registration_fallback(&expected.registration, &current.registration)
                {
                    expected.registration = Some(observed.clone());
                }
                if !current.same_writer_lineage(&expected) {
                    return Err(invalid_slot_record());
                }
                current.writer = None;
                current.write(&config)
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_slot_process_inner(
        &self,
        permit: &MutationPermit,
        mut binding: SlotBinding,
        operation: &str,
        resources: &PreparedAgentResources,
        plan: AgentProcessPlan,
        spawn_mode: SlotSpawnMode,
        worktree_published: bool,
    ) -> Fenced<SlotProcess> {
        let preclaimed = matches!(spawn_mode, SlotSpawnMode::PreclaimedWriter);
        let home_published = !matches!(spawn_mode, SlotSpawnMode::FreshHome(_));
        let mut launch = AgentLaunch {
            operation_id: operation.to_owned(),
            request_sha256: String::new(),
            agent_id: resources.agent_id.clone(),
            cwd: resources.worktree_path.clone(),
            home: resources.home.clone(),
            program: plan.program,
            args: plan.args,
            env: plan.env,
        };
        launch.request_sha256 = launch.payload_sha256();
        let (environment, cgroup) = match async {
            self.validate_launch(&launch, home_published, worktree_published, None)
                .await?;
            let environment = self.slot_launch_environment(&launch, operation).await?;
            #[cfg(target_os = "linux")]
            let cgroup = SlotCgroup::create(&self.boot_id, launch.agent_id.as_str(), operation)
                .map_err(finality)?
                .map(Arc::new);
            #[cfg(not(target_os = "linux"))]
            let cgroup: Option<std::fs::File> = None;
            Ok::<_, RuntimeError>((environment, cgroup))
        }
        .await
        {
            Ok(ready) => ready,
            Err(error) => {
                if let Some(retained) = slot_preparation_cleanup(preclaimed, &binding) {
                    if let Err(refusal) = self.clear_unspawned_writer(permit, retained).await? {
                        return Ok(Err(refusal));
                    }
                }
                return Err(error);
            }
        };
        #[cfg(target_os = "linux")]
        let entry = cgroup.as_deref().map(SlotCgroup::entry_file);
        #[cfg(not(target_os = "linux"))]
        let entry = cgroup.as_ref();

        let make_writer = || SlotWriter {
            boot: self.boot_id.clone(),
            operation: operation.to_owned(),
        };
        binding = match spawn_mode {
            SlotSpawnMode::FreshHome(home_plan) => {
                let writer = make_writer();
                let config = self.config.clone();
                match self
                    .mutations
                    .mutation_ledger()?
                    .publish_mutation(permit, move || {
                        let mut current = SlotBinding::read(&config, &binding.slot)?
                            .ok_or_else(invalid_slot_record)?;
                        let mut expected = binding.clone();
                        if let Some(observed) = slot_registration_fallback(
                            &expected.registration,
                            &current.registration,
                        ) {
                            expected.registration = Some(observed.clone());
                        }
                        if !current.same_writer_lineage(&expected) {
                            return Err(invalid_slot_record());
                        }
                        if let Some(adoption) = current.home_adoption.as_mut() {
                            adoption.populated = true;
                        }
                        current.publish_initial_home(&config, &home_plan, Some(writer))
                    })
                    .await?
                {
                    Ok(updated) => updated,
                    Err(refusal) => return Ok(Err(refusal)),
                }
            }
            SlotSpawnMode::ClaimWriter => {
                binding.writer = Some(make_writer());
                if let Err(refusal) = self.write_slot_binding(permit, binding.clone()).await? {
                    return Ok(Err(refusal));
                }
                binding
            }
            SlotSpawnMode::PreclaimedWriter => binding,
        };
        let spawn_dir = slot_spawn_directory(
            worktree_published,
            Path::new(&launch.cwd),
            Path::new(&launch.home),
        );
        let bridge = match Bridge::start_contained_in(&launch, spawn_dir, &environment, true, entry)
        {
            Ok(bridge) => Arc::new(bridge),
            Err(error) => return self.refuse_slot_spawn(permit, &binding, error).await,
        };

        #[cfg(target_os = "linux")]
        let custody = match slot_spawn_custody(
            bridge
                .writer_session_identity()
                .map(|identity| SlotProcessGroup::capture(identity, cgroup.clone())),
            cgroup,
        ) {
            SlotSpawnCustody::Verified(group) => SlotCustody::Verified(group),
            SlotSpawnCustody::Unconfirmed(retained) => SlotCustody::Unconfirmed(retained),
        };
        Ok(Ok(SlotProcess::new(
            launch,
            bridge,
            #[cfg(target_os = "linux")]
            custody,
        )))
    }
}

// formal: no decision — Borrow the writer boot and operation for the process custody rules.
fn writer_view(writer: &SlotWriter) -> SlotWriterView<'_> {
    SlotWriterView {
        boot: &writer.boot,
        operation: writer.operation.as_bytes(),
    }
}

// formal: no decision — Borrow the original resource receipt fields for comparison.
fn receipt_resources(resources: &PreparedAgentResources) -> SlotReceiptResources<'_> {
    SlotReceiptResources {
        slot: resources.agent_id.as_str().as_bytes(),
        worktree: resources.worktree_path.as_bytes(),
        branch: resources.branch.as_bytes(),
        base: resources.base_commit.as_bytes(),
        home: resources.home.as_bytes(),
    }
}

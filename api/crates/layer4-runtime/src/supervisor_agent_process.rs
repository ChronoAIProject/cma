use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use layer3_adapter::wire::v4::{
    AgentProcessPlan, OpenAgentCompleteReceipt, PreparedAgentResources, RestartAgentPayload,
    RestartAgentReceipt, StopAgentPayload, StopAgentReceipt,
};
use layer3_adapter::{AgentHomePlan, AgentLaunch, AgentSlot};

use super::agent::receipts::{
    invalid_slot_record, slot_record_io, slot_registration, DirectoryIdentity, SlotBinding,
    SlotWriter,
};
use super::agent::slot_v4::SlotProcess;
#[cfg(target_os = "linux")]
use super::agent::slot_v4::{finality, SlotCustody};
use super::agent_resources::slot_workspace;
use crate::bridge::Bridge;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
#[cfg(target_os = "linux")]
use crate::writer_process::slot_process_group::{SlotCgroup, SlotProcessGroup};

use super::{AgentProcess, Supervisor};

pub(in crate::supervisor) enum SlotSpawnMode {
    FreshHome(AgentHomePlan),
    ClaimWriter,
    PreclaimedWriter,
}

impl Supervisor {
    pub(crate) fn validate_slot_launch_plan(&self, plan: &AgentProcessPlan) -> Result<()> {
        super::agent::validate_program(&plan.program, &plan.args)?;
        self.process_environment(&plan.env).map(drop)
    }

    fn launch_environment(&self, launch: &AgentLaunch) -> Result<BTreeMap<String, String>> {
        let mut environment = self.process_environment(&launch.env)?;
        environment.insert("HOME".into(), launch.home.clone());
        environment.insert(
            "CMA_BROWSER_SOCKET".into(),
            crate::browser::directory(&self.config, &self.boot_id, launch.agent_id.as_str())
                .join("browser.sock")
                .to_string_lossy()
                .into_owned(),
        );
        Ok(environment)
    }

    pub(crate) fn validate_retained_worktree_incarnation(incarnation_id: &str) -> Result<()> {
        if incarnation_id.len() != 64
            || !incarnation_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(RuntimeError::rejected(
                "worktree_incarnation_unconfirmed",
                "the tombstone does not name a retained Worktree operation",
            ));
        }
        Ok(())
    }

    pub(crate) fn slot_branch_marker(operation: &str) -> String {
        format!("CMA slot {operation}")
    }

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
        Ok(observed.stdout.trim() == expected)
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
        let identity = DirectoryIdentity::inspect(&tree)?.ok_or_else(invalid_slot_record)?;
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
            if binding.worktree.workspace != workspace
                || binding.worktree.name != name
                || binding.worktree_identity != Some(identity)
            {
                continue;
            }
            let operation = binding.worktree_operation()?;
            let (registration, identity) = binding.registration.as_ref().ok_or_else(unconfirmed)?;
            identity.require(registration)?;
            if slot_registration(home, &binding.worktree, &tree, operation)?.as_ref()
                != Some(registration)
                || outcome.replace(operation == incarnation_id).is_some()
            {
                return Err(unconfirmed());
            }
        }
        outcome.ok_or_else(unconfirmed)
    }

    pub(crate) async fn stop_agent_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: StopAgentPayload,
    ) -> Fenced<StopAgentReceipt> {
        if matches!(
            permit.scope(),
            MutationScope::Sandbox | MutationScope::Credential
        ) {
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
        Ok(Ok(StopAgentReceipt {
            rt_op_id: request.rt_op_id,
            slot: request.slot,
            live_processes: 0,
        }))
    }

    pub(crate) async fn restart_agent_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: RestartAgentPayload,
    ) -> Fenced<RestartAgentReceipt> {
        match self
            .reopen_slot(
                permit,
                &request.rt_op_id,
                request.agent,
                SlotSpawnMode::ClaimWriter,
            )
            .await?
        {
            Ok(reopened) => Ok(Ok(RestartAgentReceipt {
                rt_op_id: request.rt_op_id,
                reopened,
            })),
            Err(refusal) => Ok(Err(refusal)),
        }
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

    /// Serialize the short prior-boot absence check, launch validation, spawn,
    /// and `agents` registration window under `worktree_gate -> spawn_slot_gate`
    /// so concurrent opens and restarts enforce `MAX_AGENT_SLOTS` and unique
    /// worktrees atomically and prior-boot writer absence scans cannot race
    /// with a sibling slot's transient Git child, without holding any lock
    /// across ACP/MCP startup confirmation.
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
        if matches!(spawn_mode, SlotSpawnMode::PreclaimedWriter) {
            let expected = SlotWriter {
                boot: self.boot_id.clone(),
                operation: operation.to_owned(),
            };
            if binding.writer.as_ref() != Some(&expected) {
                return Err(invalid_slot_record());
            }
        } else if let Some(writer) = &binding.writer {
            self.require_prior_writer_absence(&writer.boot)?;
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
        if binding.writer.is_some() {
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

    async fn register_slot_process(&self, agent_id: &AgentSlot, process: Arc<SlotProcess>) {
        self.agents.write().await.insert(
            agent_id.clone(),
            AgentProcess {
                launch: process.launch.clone(),
                bridge: process.bridge.clone(),
                slot: Some(process),
                prepared_probe_fence: std::sync::atomic::AtomicU64::new(0),
            },
        );
    }

    async fn clear_unspawned_writer(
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
                if expected.registration.is_none() {
                    expected.registration = current.registration.clone();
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
            self.validate_launch(&launch, home_published, worktree_published)
                .await?;
            let mut environment = self.launch_environment(&launch)?;
            environment.insert("CMA_SLOT_OPERATION".into(), operation.to_owned());
            // Skip duplicate config/read deduplication in ACP's createSessionConfig;
            // open_completion_runtime still verifies !configured.has(server.name).
            environment
                .entry("DISABLE_MCP_CONFIG_FILTERING".into())
                .or_insert_with(|| "true".into());
            // Defer empty initial conversation flush off the open_agent critical path;
            // SlotProcess::quiesce waits for the conversation header before stopping.
            environment
                .entry("CMA_DEFER_EMPTY_PERSIST".into())
                .or_insert_with(|| "true".into());
            if self.credential.has_github_repository_scope().await {
                environment.insert(
                    crate::github_proxy::ACCESS_PATH_ENV.into(),
                    crate::upstream::github_scope::ACCESS_PATH.into(),
                );
            }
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
                if preclaimed {
                    if let Err(refusal) = self.clear_unspawned_writer(permit, &binding).await? {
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
                        if expected.registration.is_none() {
                            expected.registration = current.registration.clone();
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
        let spawn_dir = if worktree_published {
            Path::new(&launch.cwd)
        } else {
            Path::new(&launch.home)
        };
        let bridge = match Bridge::start_contained_in(&launch, spawn_dir, &environment, true, entry)
        {
            Ok(bridge) => Arc::new(bridge),
            Err(error) => {
                // Command::spawn supplies the OS error. Bridge post-spawn
                // invariant errors carry no OS code and keep the writer held.
                if error.raw_os_error().is_some() {
                    if let Err(refusal) = self.clear_unspawned_writer(permit, &binding).await? {
                        return Ok(Err(refusal));
                    }
                }
                return Err(RuntimeError::unavailable(
                    "agent_spawn_failed",
                    error.to_string(),
                ));
            }
        };

        #[cfg(target_os = "linux")]
        let custody = match bridge
            .writer_session_identity()
            .map(|identity| SlotProcessGroup::capture(identity, cgroup.clone()))
        {
            Some(Ok(group)) => SlotCustody::Verified(group),
            _ => SlotCustody::Unconfirmed(cgroup),
        };
        Ok(Ok(SlotProcess::new(
            launch,
            bridge,
            #[cfg(target_os = "linux")]
            custody,
        )))
    }
}

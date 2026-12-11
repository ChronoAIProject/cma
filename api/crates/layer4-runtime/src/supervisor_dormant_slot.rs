use std::path::Path;
use std::sync::Arc;

use layer3_adapter::wire::v4::{AgentProcessPlan, PreparedAgentResources};
use layer3_adapter::{AgentLaunch, AgentSlot, ConversationId};
use tokio::time::Instant;

use super::agent::receipts::{invalid_slot_record, SlotBinding, SlotWriter};
#[cfg(target_os = "linux")]
use super::agent::slot_v4::SlotCustody;
use super::agent::slot_v4::{finality, SlotProcess};
use super::Supervisor;
use crate::bridge::Bridge;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit};
use crate::workspace_removal_paths::{self, Presence};
#[cfg(target_os = "linux")]
use crate::writer_process::slot_process_group::{SlotCgroup, SlotProcessGroup};

pub(in crate::supervisor) struct DormantReopenSlot {
    pub agent_id: AgentSlot,
    pub rt_op_id: String,
    pub conversation_id: ConversationId,
    pub resources: PreparedAgentResources,
    pub launch: AgentProcessPlan,
}

impl Supervisor {
    pub(in crate::supervisor) async fn slot_launch_environment(
        &self,
        launch: &AgentLaunch,
        operation: &str,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let mut environment = self.launch_environment(launch)?;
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
        Ok(environment)
    }

    pub(crate) async fn dormant_slot_identity(
        &self,
        agent_id: &str,
    ) -> Option<(String, ConversationId)> {
        self.dormant_slots
            .read()
            .await
            .get(&AgentSlot::new(agent_id))
            .map(|slot| (slot.rt_op_id.clone(), slot.conversation_id.clone()))
    }

    #[cfg(test)]
    pub(crate) async fn has_dormant_slot(&self, agent_id: &str) -> bool {
        self.dormant_slot_identity(agent_id).await.is_some()
    }

    /// Return the live bridge for `agent_id`, lazily materializing a dormant
    /// batch-reopened slot on first attachment with per-slot coalescing.
    pub(crate) async fn ensure_bridge(&self, agent_id: &str) -> Result<Option<Arc<Bridge>>> {
        if let Some(bridge) = self.bridge(agent_id).await {
            return Ok(Some(bridge));
        }
        let slot = AgentSlot::new(agent_id);
        if !self.dormant_slots.read().await.contains_key(&slot) {
            return Ok(None);
        }
        // Strict lock order: operation_gate -> slot_gate -> worktree_gate -> spawn_slot_gate -> agents -> dormant_slots.
        let _operation = self.operation_gate.read().await;
        let _slot_guard = self.slot_gate(agent_id).lock_owned().await;
        if let Some(bridge) = self.bridge(agent_id).await {
            return Ok(Some(bridge));
        }
        let Some(dormant) = self.dormant_slots.read().await.get(&slot).cloned() else {
            return Ok(None);
        };
        self.materialize_dormant_slot(&dormant).await.map(Some)
    }

    async fn materialize_dormant_slot(&self, dormant: &DormantReopenSlot) -> Result<Arc<Bridge>> {
        let started = Instant::now();
        self.require_credentialed().await?;
        let _worktree = self.worktree_gate.lock().await;
        let _spawn = self.spawn_slot_gate.lock().await;
        if let Some(bridge) = self.bridge(dormant.agent_id.as_str()).await {
            return Ok(bridge);
        }
        let binding =
            SlotBinding::read(&self.config, &dormant.agent_id)?.ok_or_else(invalid_slot_record)?;
        let expected_writer = SlotWriter {
            boot: self.boot_id.clone(),
            operation: dormant.rt_op_id.clone(),
        };
        if binding.writer.as_ref() != Some(&expected_writer)
            || binding.conversation.as_ref() != Some(&dormant.conversation_id)
            || binding.home_adoption.is_some()
            || binding.resources.as_ref() != Some(&dormant.resources)
            || workspace_removal_paths::inspect_live(
                &self.config.home,
                &binding.workspace,
                &binding.worktree.workspace,
            )? != Presence::Original
        {
            return Err(invalid_slot_record());
        }
        binding
            .home_identity
            .ok_or_else(invalid_slot_record)?
            .require(&self.config.home, Path::new(&dormant.resources.home))?;
        binding
            .worktree_identity
            .ok_or_else(invalid_slot_record)?
            .require(
                &self.config.home,
                Path::new(&dormant.resources.worktree_path),
            )?;
        let mut launch = AgentLaunch {
            operation_id: dormant.rt_op_id.clone(),
            request_sha256: String::new(),
            agent_id: dormant.agent_id.clone(),
            cwd: dormant.resources.worktree_path.clone(),
            home: dormant.resources.home.clone(),
            program: dormant.launch.program.clone(),
            args: dormant.launch.args.clone(),
            env: dormant.launch.env.clone(),
        };
        launch.request_sha256 = launch.payload_sha256();
        self.validate_launch(&launch, true, true, Some(&dormant.agent_id))
            .await?;
        let environment = self
            .slot_launch_environment(&launch, &dormant.rt_op_id)
            .await?;
        #[cfg(target_os = "linux")]
        let cgroup = SlotCgroup::create(&self.boot_id, launch.agent_id.as_str(), &dormant.rt_op_id)
            .map_err(finality)?
            .map(Arc::new);
        #[cfg(not(target_os = "linux"))]
        let cgroup: Option<std::fs::File> = None;
        #[cfg(target_os = "linux")]
        let entry = cgroup.as_deref().map(SlotCgroup::entry_file);
        #[cfg(not(target_os = "linux"))]
        let entry = cgroup.as_ref();
        // Spawn a fresh ACP bridge in its preclaimed slot without running
        // startupVerify session/resume so AM executes a single initialize +
        // session/load with cma_access configured on first attach.
        let bridge =
            Bridge::start_contained_in(&launch, Path::new(&launch.cwd), &environment, true, entry)
                .map(Arc::new)
                .map_err(|error| {
                    RuntimeError::unavailable("agent_spawn_failed", error.to_string())
                })?;
        #[cfg(target_os = "linux")]
        let custody = match bridge
            .writer_session_identity()
            .map(|identity| SlotProcessGroup::capture(identity, cgroup.clone()))
        {
            Some(Ok(group)) => SlotCustody::Verified(group),
            _ => SlotCustody::Unconfirmed(cgroup),
        };
        let process = Arc::new(SlotProcess::new(
            launch,
            Arc::clone(&bridge),
            #[cfg(target_os = "linux")]
            custody,
        ));
        process.bind_dormant_conversation(dormant.conversation_id.clone())?;
        process.publish_operation(dormant.rt_op_id.clone());
        self.register_slot_process(&dormant.agent_id, process).await;
        tracing::info!(
            event = "agent_slot_operation",
            action = "lazy_materialize",
            boot = self.boot_id,
            slot = dormant.agent_id.as_str(),
            rt_op_id = dormant.rt_op_id,
            spawn_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        );
        Ok(bridge)
    }

    pub(in crate::supervisor) async fn stop_dormant_slot(
        &self,
        permit: &MutationPermit,
        slot: &AgentSlot,
        binding: &mut Option<SlotBinding>,
        dormant: Arc<DormantReopenSlot>,
    ) -> Fenced<()> {
        let writer = binding.as_ref().and_then(|binding| binding.writer.as_ref());
        if writer.is_none_or(|writer| {
            writer.boot != self.boot_id || writer.operation != dormant.rt_op_id
        }) {
            return Err(finality(
                "dormant slot disagrees with the recorded slot writer",
            ));
        }
        if let Some(binding) = binding.take() {
            if let Err(refusal) = self.clear_slot_writer(permit, binding).await? {
                return Ok(Err(refusal));
            }
        }
        self.dormant_slots.write().await.remove(slot);
        self.browsers.lock().await.remove(slot);
        Ok(Ok(()))
    }

    pub(in crate::supervisor) fn require_prior_writer_absence(&self, boot: &str) -> Result<()> {
        if boot == self.boot_id {
            return Err(finality("known slot writer has no in-memory custody"));
        }
        // As PID 1 this supervisor began its PID namespace, and a runtime
        // process prepares exactly one boot. A different boot therefore ran
        // in another namespace: its processes died with that namespace's init
        // or are invisible here. The scan cannot find that writer and would
        // only refuse this boot's own Agents, desktop and Sandbox software.
        if std::process::id() == 1 {
            return Ok(());
        }
        self.writer_boundary.require_no_writers().map_err(finality)
    }

    pub(in crate::supervisor) async fn check_slot_publication(
        &self,
        permit: &MutationPermit,
    ) -> Fenced<()> {
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, || Ok(()))
            .await
    }

    pub(in crate::supervisor) async fn confirm_slot_process(
        &self,
        permit: &MutationPermit,
        operation: &str,
        resources: &PreparedAgentResources,
        plan: AgentProcessPlan,
        conversation: Option<&ConversationId>,
        spawn_mode: crate::supervisor::agent_process::SlotSpawnMode,
    ) -> Fenced<(ConversationId, u64, u64)> {
        let (process, confirmed, spawn_ms, verify_ms) = match self
            .spawn_and_confirm_slot_process(
                permit,
                operation,
                resources,
                plan,
                conversation,
                spawn_mode,
            )
            .await?
        {
            Ok(confirmed) => confirmed,
            Err(refusal) => return Ok(Err(refusal)),
        };
        self.publish_confirmed_conversation(permit, process, confirmed, spawn_ms, verify_ms)
            .await
    }

    pub(crate) async fn slot_attachment_launch_key(
        &self,
        slot: &AgentSlot,
        operation: &str,
    ) -> Option<String> {
        self.agents
            .read()
            .await
            .get(slot)?
            .slot
            .as_ref()?
            .attachment_launch_key(operation)
    }
}

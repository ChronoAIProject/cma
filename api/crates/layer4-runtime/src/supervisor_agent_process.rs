use std::sync::Arc;

use layer3_adapter::wire::v4::{AgentProcessPlan, PreparedAgentResources};
use layer3_adapter::AgentLaunch;

use super::agent::receipts::{invalid_slot_record, SlotBinding, SlotWriter};
use super::agent::slot_v4::SlotProcess;
#[cfg(target_os = "linux")]
use super::agent::slot_v4::{finality, SlotCustody};
use crate::bridge::Bridge;
use crate::failure::RuntimeError;
use crate::mutation_ledger::{Fenced, MutationPermit};
#[cfg(target_os = "linux")]
use crate::writer_process::slot_process_group::{SlotCgroup, SlotProcessGroup};

use super::{AgentProcess, Supervisor};

impl Supervisor {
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
    ) -> Fenced<Arc<SlotProcess>> {
        let _worktree = self.worktree_gate.lock().await;
        let _spawn = self.spawn_slot_gate.lock().await;
        let binding = SlotBinding::read(&self.config, &resources.agent_id)?
            .ok_or_else(invalid_slot_record)?;
        if let Some(writer) = &binding.writer {
            self.require_prior_writer_absence(&writer.boot)?;
        }
        let process = match self
            .start_slot_process(permit, binding, operation, resources, plan)
            .await?
        {
            Ok(process) => Arc::new(process),
            Err(refusal) => return Ok(Err(refusal)),
        };
        self.agents.write().await.insert(
            resources.agent_id.clone(),
            AgentProcess {
                launch: process.launch.clone(),
                bridge: process.bridge.clone(),
                slot: Some(process.clone()),
                prepared_probe_fence: std::sync::atomic::AtomicU64::new(0),
            },
        );
        Ok(Ok(process))
    }

    pub(in crate::supervisor) async fn start_slot_process(
        &self,
        permit: &MutationPermit,
        mut binding: SlotBinding,
        operation: &str,
        resources: &PreparedAgentResources,
        plan: AgentProcessPlan,
    ) -> Fenced<SlotProcess> {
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
        self.validate_launch(&launch).await?;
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
        #[cfg(target_os = "linux")]
        let entry = cgroup.as_deref().map(SlotCgroup::entry_file);
        #[cfg(not(target_os = "linux"))]
        let entry = None;

        binding.writer = Some(SlotWriter {
            boot: self.boot_id.clone(),
            operation: operation.to_owned(),
        });
        if let Err(refusal) = self.write_slot_binding(permit, binding.clone()).await? {
            return Ok(Err(refusal));
        }
        let bridge = match Bridge::start_contained(&launch, &environment, true, entry) {
            Ok(bridge) => Arc::new(bridge),
            Err(error) => {
                // Command::spawn supplies the OS error. Bridge post-spawn
                // invariant errors carry no OS code and keep the writer held.
                if error.raw_os_error().is_some() {
                    let config = self.config.clone();
                    if let Err(refusal) = self
                        .mutations
                        .mutation_ledger()?
                        .publish_mutation(permit, move || {
                            let mut current = SlotBinding::read(&config, &binding.slot)?
                                .ok_or_else(super::agent::receipts::invalid_slot_record)?;
                            if !current.same_writer_lineage(&binding) {
                                return Err(super::agent::receipts::invalid_slot_record());
                            }
                            current.writer = None;
                            current.write(&config)
                        })
                        .await?
                    {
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

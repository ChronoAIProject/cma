use std::sync::Arc;

use layer3_adapter::wire::v4::{AgentProcessPlan, PreparedAgentResources};
use layer3_adapter::AgentLaunch;

use super::agent::receipts::{SlotBinding, SlotWriter};
use super::agent::slot_v4::{finality, SlotProcess};
use crate::bridge::Bridge;
use crate::failure::RuntimeError;
use crate::mutation_ledger::{Fenced, MutationPermit};
#[cfg(target_os = "linux")]
use crate::writer_process::slot_process_group::{SlotCgroup, SlotProcessGroup};

use super::Supervisor;

impl Supervisor {
    pub(crate) fn agent_process_restart_enabled(&self) -> bool {
        self.config.agent_process_restart_enabled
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
        if let Err(refusal) = self.write_slot_binding(permit, binding).await? {
            return Ok(Err(refusal));
        }
        let bridge = Arc::new(
            Bridge::start_contained(
                &launch,
                &environment,
                self.config.capacity_recovery_enabled,
                entry,
            )
            .map_err(|error| RuntimeError::unavailable("agent_spawn_failed", error.to_string()))?,
        );

        #[cfg(target_os = "linux")]
        let custody = {
            let root = bridge
                .writer_session_root()
                .ok_or_else(|| finality("slot bridge has no observable leader"))?;
            match SlotProcessGroup::capture(root, cgroup.clone()) {
                Ok(custody) => custody,
                Err(error) => {
                    // Pre-exec already entered the pinned cgroup. It remains
                    // safe to signal even when the leader exited during spawn.
                    if let Some(cgroup) = cgroup {
                        cgroup.kill().map_err(finality)?;
                    }
                    return Err(finality(error));
                }
            }
        };
        Ok(Ok(SlotProcess::new(
            launch,
            bridge,
            #[cfg(target_os = "linux")]
            custody,
        )))
    }
}

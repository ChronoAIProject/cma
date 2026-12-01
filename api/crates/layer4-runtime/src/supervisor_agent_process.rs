use std::sync::Arc;

use layer3_adapter::wire::v4::{AgentProcessPlan, PreparedAgentResources};
use layer3_adapter::AgentLaunch;

use super::agent::receipts::{SlotBinding, SlotWriter};
use super::agent::slot_v4::SlotProcess;
#[cfg(target_os = "linux")]
use super::agent::slot_v4::{finality, SlotCustody};
use crate::bridge::Bridge;
use crate::failure::RuntimeError;
use crate::mutation_ledger::{Fenced, MutationPermit};
#[cfg(target_os = "linux")]
use crate::writer_process::slot_process_group::{SlotCgroup, SlotProcessGroup};

use super::Supervisor;

impl Supervisor {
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

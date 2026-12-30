use cma_runtime_wire::prepared_agent_status::{PreparedAgentStatus, PreparedAgentStatusRequest};
use cma_runtime_wire::runtime_status::{RuntimeStatus, RuntimeStatusRequest};

use super::agent::receipts::SlotBinding;
use super::{Phase, Supervisor};
use crate::failure::{Result, RuntimeError};

impl Supervisor {
    pub(crate) fn supports_exact_github_credential_route(&self) -> bool {
        self.config.github_proxy.is_some()
    }

    pub(crate) fn startup_policy_observation(
        &self,
        runtime: RuntimeStatus,
    ) -> cma_runtime_wire::runtime_startup_policy::RuntimeStartupPolicyObservation {
        cma_runtime_wire::runtime_startup_policy::RuntimeStartupPolicyObservation {
            runtime,
            // Contract 4 uses indexed recovery and has no serving V1 override.
            legacy_journal_recovery_enabled: false,
        }
    }

    pub(crate) async fn ledger_observation(
        &self,
        runtime: RuntimeStatus,
    ) -> Result<cma_runtime_wire::runtime_ledger_status::RuntimeLedgerObservation> {
        let request = RuntimeStatusRequest {
            sandbox_id: self.config.sandbox_id.clone(),
            generation: self.config.generation,
            home_identity: self.config.home_identity.clone().ok_or_else(invalid)?,
        };
        let observation = cma_runtime_wire::runtime_ledger_status::RuntimeLedgerObservation::new(
            runtime,
            self.mutations.observation().await?,
        );
        observation.validate_for(&request).map_err(|_| invalid())?;
        Ok(observation)
    }

    pub(super) async fn tool_proxy_status(
        &self,
        request: cma_runtime_wire::tool_proxy::ToolProxyRequest,
    ) -> Result<cma_runtime_wire::tool_proxy::ToolProxyStatus> {
        let invalid = || {
            RuntimeError::rejected(
                "tool_proxy_unavailable",
                "runtime cannot prove the requested tool endpoint",
            )
        };
        request.validate().map_err(|_| invalid())?;
        if request.sandbox_id != self.config.sandbox_id
            || request.generation != self.config.generation
            || self
                .config
                .tool_proxy
                .as_ref()
                .map(|config| config.upstream.as_str())
                != Some(request.endpoint.as_str())
            || self.credential.tool_proxy_generation().await != Some(request.credential_generation)
        {
            return Err(invalid());
        }
        let status = cma_runtime_wire::tool_proxy::ToolProxyStatus {
            request,
            boot_id: self.boot_id.clone(),
        };
        status
            .validate_for(&status.request)
            .map_err(|_| invalid())?;
        Ok(status)
    }

    pub(super) async fn runtime_status(
        &self,
        request: RuntimeStatusRequest,
    ) -> Result<RuntimeStatus> {
        request.validate().map_err(|_| invalid())?;
        if request.sandbox_id != self.config.sandbox_id
            || request.generation != self.config.generation
            || self.config.home_identity.as_ref() != Some(&request.home_identity)
        {
            return Err(invalid());
        }
        let phase = self.phase.read().await;
        let home = crate::persistent_home::verify(&self.config)?.ok_or_else(invalid)?;
        let installation = crate::install_state::inspect(&self.config)?;
        let durable_ready = home.installation_ready(installation.as_ref())?;
        let installation_ready = matches!(*phase, Phase::Installed | Phase::Credentialed);
        if installation_ready && !durable_ready {
            return Err(RuntimeError::unavailable(
                "runtime_status_inconsistent",
                "runtime readiness is not supported by durable home state",
            ));
        }
        let agent_processes = {
            let agents = self.agents.read().await;
            let dormant = self.dormant_slots.read().await;
            let live = agents
                .values()
                .filter(|agent| {
                    !agent.bridge.is_ended()
                        && agent.slot.as_ref().is_none_or(|slot| !slot.is_sealed())
                })
                .count();
            (live + dormant.len()).try_into().map_err(|_| invalid())?
        };
        let mut status = RuntimeStatus {
            agent_browser: false,
            agent_filesystem: crate::agent_attachment::supported(&self.config),
            agent_attachment_upload: crate::agent_attachment::supported(&self.config),
            agent_skill_install: true,
            agent_skill_upgrade: false,
            agent_model_catalog: true,
            exact_github_credential_route: false,
            github_repository_scope: false,
            sandbox_id: request.sandbox_id.clone(),
            generation: request.generation,
            home_identity: request.home_identity.clone(),
            boot_id: self.boot_id.clone(),
            installation_ready,
            credential_ready: *phase == Phase::Credentialed,
            restore_pending: false,
            agent_processes,
            owner_watermark: None,
        };
        status.owner_watermark = Some(self.runtime_status_watermark(&status).await?);
        status.validate_for(&request).map_err(|_| invalid())?;
        Ok(status)
    }

    pub(crate) async fn current_runtime_status(&self) -> Result<RuntimeStatus> {
        let request = RuntimeStatusRequest {
            sandbox_id: self.config.sandbox_id.clone(),
            generation: self.config.generation,
            home_identity: self.config.home_identity.clone().ok_or_else(invalid)?,
        };
        self.runtime_status(request).await
    }

    pub(crate) async fn runtime_status_watermark(
        &self,
        status: &RuntimeStatus,
    ) -> Result<cma_runtime_wire::owner_protocol::SandboxOwnerWatermark> {
        let receiver = cma_runtime_wire::wire::v4::RuntimeIdentity {
            sandbox_id: status.sandbox_id.clone(),
            generation: status.generation,
            home_identity: status.home_identity.clone(),
            boot_id: status.boot_id.clone(),
        };
        self.manager_ownership.sandbox_watermark(&receiver).await
    }

    pub(super) async fn prepared_agent_status(
        &self,
        request: PreparedAgentStatusRequest,
    ) -> Result<PreparedAgentStatus> {
        request.validate().map_err(|_| {
            prepared_invalid(
                "prepared_agent_identity_invalid",
                "prepared agent status request is invalid",
            )
        })?;
        if request.sandbox_id != self.config.sandbox_id
            || request.generation != self.config.generation
            || self.config.home_identity.as_ref() != Some(&request.home_identity)
            || request.boot_id != self.boot_id
        {
            return Err(prepared_invalid(
                "prepared_agent_identity_invalid",
                "prepared agent status does not match this runtime boot or identity",
            ));
        }
        let home = crate::persistent_home::verify(&self.config)?.ok_or_else(|| {
            prepared_invalid(
                "prepared_agent_identity_invalid",
                "prepared agent status requires a bound persistent home",
            )
        })?;
        let installation = crate::install_state::inspect(&self.config)?;
        if !home.installation_ready(installation.as_ref())? {
            return Err(prepared_invalid(
                "prepared_agent_not_unowned",
                "prepared runtime installation proof is absent",
            ));
        }
        if *self.phase.read().await != Phase::Installed {
            return Err(prepared_invalid(
                "prepared_agent_not_unowned",
                "prepared runtime is not in the unowned installed phase",
            ));
        }
        self.mutations
            .mutation_ledger()?
            .verify_prepared_slot_authority(
                request.workspace_id.clone(),
                request.slot.as_str().to_owned(),
                request.open_rt_op_id.clone(),
                self.boot_id.clone(),
                request.authority_fence,
            )
            .await?;
        let binding = SlotBinding::read(&self.config, &request.slot)?.ok_or_else(|| {
            prepared_invalid(
                "prepared_agent_slot_invalid",
                "prepared agent slot binding is absent",
            )
        })?;
        let Some(resources) = binding.resources.as_ref() else {
            return Err(prepared_invalid(
                "prepared_agent_slot_invalid",
                "prepared agent slot resources are absent",
            ));
        };
        if binding.slot != request.slot
            || binding.workspace != request.workspace_id
            || binding.operation != request.open_rt_op_id
            || binding.conversation.as_ref() != Some(&request.conversation_id)
            || binding.home_adoption.is_some()
            || !binding.writer.as_ref().is_some_and(|writer| {
                writer.boot == self.boot_id && writer.operation == request.open_rt_op_id
            })
            || crate::workspace_removal_paths::inspect_live(
                &self.config.home,
                &binding.workspace,
                &binding.worktree.workspace,
            )? != crate::workspace_removal_paths::Presence::Original
            || binding.home_identity.is_none_or(|id| {
                id.require(&self.config.home, std::path::Path::new(&resources.home))
                    .is_err()
            })
            || !binding.worktree_identity.is_some_and(|id| {
                id.require(
                    &self.config.home,
                    std::path::Path::new(&resources.worktree_path),
                )
                .is_ok()
            })
        {
            return Err(prepared_invalid(
                "prepared_agent_slot_invalid",
                "prepared agent slot binding does not match the recorded open operation",
            ));
        }
        let phase = self.phase.read().await;
        if *phase != Phase::Installed {
            return Err(prepared_invalid(
                "prepared_agent_not_unowned",
                "prepared runtime left the unowned installed phase",
            ));
        }
        let agents = self.agents.read().await;
        let Some(agent_process) = agents.get(&request.slot) else {
            return Err(prepared_invalid(
                "prepared_agent_not_live",
                "prepared agent process is not live",
            ));
        };
        let Some(slot_process) = agent_process.slot.as_ref() else {
            return Err(prepared_invalid(
                "prepared_agent_not_live",
                "prepared agent process is not live",
            ));
        };
        if slot_process.bridge.is_ended() {
            return Err(prepared_invalid(
                "prepared_agent_not_live",
                "prepared agent process has exited",
            ));
        }
        if slot_process
            .attachment_launch_key(&request.open_rt_op_id)
            .as_deref()
            != Some(request.open_rt_op_id.as_str())
            || !slot_process.confirms_conversation(&request.conversation_id)
            || slot_process.launch.cwd != resources.worktree_path
            || slot_process.launch.home != resources.home
        {
            return Err(prepared_invalid(
                "prepared_agent_session_mismatch",
                "prepared agent process does not match the accepted open operation or conversation",
            ));
        }
        if !agent_process.observe_prepared_probe_fence(request.authority_fence) {
            return Err(prepared_invalid(
                "prepared_agent_stale_fence",
                "prepared agent status authority fence is behind a newer preparation claim",
            ));
        }
        drop(agents);
        drop(phase);
        let status = PreparedAgentStatus {
            sandbox_id: request.sandbox_id.clone(),
            generation: request.generation,
            home_identity: request.home_identity.clone(),
            boot_id: self.boot_id.clone(),
            workspace_id: request.workspace_id.clone(),
            slot: request.slot.clone(),
            open_rt_op_id: request.open_rt_op_id.clone(),
            conversation_id: request.conversation_id.clone(),
            authority_fence: request.authority_fence,
        };
        status.validate_for(&request).map_err(|_| {
            prepared_invalid(
                "prepared_agent_identity_invalid",
                "prepared agent status failed response validation",
            )
        })?;
        Ok(status)
    }
}

fn prepared_invalid(code: &'static str, detail: &'static str) -> RuntimeError {
    RuntimeError::rejected(code, detail)
}

fn invalid() -> RuntimeError {
    RuntimeError::rejected(
        "runtime_status_identity_invalid",
        "runtime status identity does not match this persistent runtime",
    )
}

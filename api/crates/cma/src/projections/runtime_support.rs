//! Runtime capability probes for Agent skill and model REST support.

use std::sync::Arc;

use layer2_core::sandbox::Sandbox;
use layer3_adapter::{RuntimeHandle, SandboxAdapter};

pub(crate) struct AdapterAgentSkillSupport(pub Arc<dyn SandboxAdapter>);

#[async_trait::async_trait]
impl layer1_public::rest::AgentSkillRuntimeSupport for AdapterAgentSkillSupport {
    async fn supported(&self, sandbox: &Sandbox) -> bool {
        self.observe(sandbox, false).await.unwrap_or(false)
    }

    async fn upgrade_supported(&self, sandbox: &Sandbox) -> bool {
        self.observe(sandbox, true).await.unwrap_or(false)
    }

    async fn checked_supported(
        &self,
        sandbox: &Sandbox,
        upgrade: bool,
    ) -> Result<bool, layer2_core::sandbox::RuntimeCapacityError> {
        self.observe(sandbox, upgrade).await
    }
}

impl AdapterAgentSkillSupport {
    async fn observe(
        &self,
        sandbox: &Sandbox,
        upgrade: bool,
    ) -> Result<bool, layer2_core::sandbox::RuntimeCapacityError> {
        let Some(binding) = &sandbox.runtime else {
            return Ok(false);
        };
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            self.0
                .runtime_status(&RuntimeHandle::new(&binding.runtime_id)),
        )
        .await;
        Ok(match result {
            Ok(Ok(status)) => {
                status.agent_skill_install
                    && (!upgrade || status.agent_skill_upgrade)
                    && status.installation_ready
                    && status.credential_ready
                    && sandbox.runtime_process_matches(&status).unwrap_or(false)
            }
            Ok(Err(error)) => {
                if let Some(capacity) =
                    layer2_core::sandbox::RuntimeCapacityError::from_adapter(&error)
                {
                    return Err(capacity);
                }
                false
            }
            _ => false,
        })
    }
}

pub(crate) struct AdapterAgentModelSupport(pub Arc<dyn SandboxAdapter>);

#[async_trait::async_trait]
impl layer1_public::rest::AgentModelRuntimeSupport for AdapterAgentModelSupport {
    async fn supported(&self, sandbox: &Sandbox) -> bool {
        self.checked_supported(sandbox).await.unwrap_or(false)
    }

    async fn checked_supported(
        &self,
        sandbox: &Sandbox,
    ) -> Result<bool, layer2_core::sandbox::RuntimeCapacityError> {
        let Some(binding) = &sandbox.runtime else {
            return Ok(false);
        };
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            self.0
                .runtime_status(&RuntimeHandle::new(&binding.runtime_id)),
        )
        .await;
        Ok(match result {
            Ok(Ok(status)) => {
                status.agent_model_catalog
                    && status.installation_ready
                    && status.credential_ready
                    && sandbox.runtime_process_matches(&status).unwrap_or(false)
            }
            Ok(Err(error)) => {
                if let Some(capacity) =
                    layer2_core::sandbox::RuntimeCapacityError::from_adapter(&error)
                {
                    return Err(capacity);
                }
                false
            }
            _ => false,
        })
    }
}

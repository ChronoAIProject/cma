use crate::{
    AgentId,
    sandbox::{Sandbox, agent_environment::EnvironmentFeature, agent_filesystem::AgentFileError},
};

/// Reads the current Browser and control capabilities for Computer recovery.
/// The caller retains custody of its deadline, timeout and authority.
#[async_trait::async_trait]
pub trait ComputerRecoveryBrowserProbe: Send + Sync {
    async fn browser_feature(&self, sandbox: &Sandbox, id: &AgentId) -> EnvironmentFeature;

    async fn browser_control_feature(
        &self,
        sandbox: &Sandbox,
        id: &AgentId,
    ) -> Result<EnvironmentFeature, AgentFileError>;
}

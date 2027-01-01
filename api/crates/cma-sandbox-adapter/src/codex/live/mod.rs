//! Codex-specific configuration, home layout, and bridge launch.

use cma_sandbox_adapter::codex_config as config;
#[path = "codex/construction_binding.rs"]
mod construction;
pub(crate) mod deliverable_output {
    pub(crate) use cma_sandbox_contract::codex::deliverable_output::{
        failure_summary, is_failed_deliverable,
    };
}
pub use construction::{CodexAdapter, CodexSandboxSpec};
mod home {
    use super::CodexConfig;
    use crate::{
        AgentHomePlan, AgentHomeRequest, AgentLaunch, AgentOpenRequest, AgentSlot, Result,
    };
    use cma_sandbox_adapter::codex_home;

    pub use codex_home::{AGENT_HOME_ROOT, BRIDGE_PROGRAM, SHARED_AUTH_PATH};

    pub fn checkpoint_exclusions(agents: &[AgentSlot]) -> Result<Vec<String>> {
        codex_home::checkpoint_exclusions(agents).map_err(Into::into)
    }

    pub fn render_agent_home(
        request: &AgentHomeRequest,
        config: &CodexConfig,
    ) -> Result<AgentHomePlan> {
        codex_home::render_agent_home(request, config).map_err(Into::into)
    }

    pub fn render_launch(request: &AgentOpenRequest) -> Result<AgentLaunch> {
        codex_home::render_launch(request).map_err(Into::into)
    }
}
#[path = "codex/recovery_driver.rs"]
mod recovery;
use cma_sandbox_adapter::codex_hosted_runtime::CodexRuntime;

use std::sync::Arc;

use tokio::sync::mpsc;

pub use config::CodexConfig;
pub use cma_sandbox_contract::codex::connections::{
    CODEX_SUBSCRIPTION_CONNECTION, CONNECTION_SERVICES, PUBLIC_CODEX_SERVICE,
};
pub use home::{
    checkpoint_exclusions, render_agent_home, render_launch, AGENT_HOME_ROOT, BRIDGE_PROGRAM,
    SHARED_AUTH_PATH,
};

#[cfg(any(test, feature = "test-support"))]
use crate::hosted::InMemoryHostedBackend;
use crate::hosted::{
    HostedAdapter, HostedAgentOpenSettings, HostedAgentRuntime, HostedBackend, HostedDeployment,
};
use crate::{
    wire::v4, AdapterCapabilities, AgentHomePlan, AgentHomeRequest, AgentLaunch, AgentOpenRequest,
    AgentSlot, ConversationChannel, ConversationUpdate, ResourceReading, RuntimeAdoptionRequest,
    RuntimeHandle, RuntimeObservation, RuntimeProvisionRequest, SandboxAdapter, SandboxSpec,
};

pub fn render_config(
    options: &crate::RuntimeOptions,
    config: &CodexConfig,
) -> crate::Result<String> {
    config::render_config(options, config).map_err(Into::into)
}

/// Render the admitted Agent home and bridge startup in one v4 open payload.
pub fn render_open_agent_plan(
    request: &AgentHomeRequest,
    worktree: v4::WorktreeTarget,
    base: String,
    config: &CodexConfig,
) -> crate::Result<v4::OpenAgentCompletePayload> {
    cma_sandbox_adapter::codex_provider::render_open_agent_plan(request, worktree, base, config)
        .map_err(Into::into)
}

#[path = "codex/adapter_binding.rs"]
mod adapter;

#[cfg(test)]
#[path = "codex/golden_tests.rs"]
mod tests;

#[cfg(test)]
mod attachments_tests;

#[cfg(test)]
mod stale_turn_tests;

#[cfg(test)]
mod termination_tests;

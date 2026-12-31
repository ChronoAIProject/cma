//! Codex-specific configuration, home layout, and bridge launch.

use cma_sandbox_adapter::codex_config as config;
mod connections;
mod construction;
pub(crate) mod deliverable_output;
pub use construction::{CodexAdapter, CodexSandboxSpec};
mod filesystem;
mod home {
    use super::CodexConfig;
    use crate::{
        AgentHomePlan, AgentHomeRequest, AgentLaunch, AgentOpenRequest, AgentSlot, Result,
    };
    use cma_sandbox_adapter::codex_home;

    pub(crate) use codex_home::expected_home;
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
mod hosted_runtime;
mod recovery;
use hosted_runtime::CodexRuntime;

use std::sync::Arc;

use tokio::sync::mpsc;

pub use config::CodexConfig;
pub use connections::{CODEX_SUBSCRIPTION_CONNECTION, CONNECTION_SERVICES, PUBLIC_CODEX_SERVICE};
pub use home::{
    checkpoint_exclusions, render_agent_home, render_launch, AGENT_HOME_ROOT, BRIDGE_PROGRAM,
    SHARED_AUTH_PATH,
};

use crate::hosted::{
    HostedAdapter, HostedAgentOpenSettings, HostedAgentRuntime, HostedBackend, HostedDeployment,
    InMemoryHostedBackend,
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
    let expected_worktree = format!(
        "{}/{}/.worktrees/{}",
        crate::DEFAULT_HOME_DIRECTORY,
        worktree.workspace,
        worktree.name,
    );
    if !crate::provider_finality::digest(&request.operation_id)
        || !request.has_valid_sha256()
        || request.options.working_directory != expected_worktree
    {
        return Err(crate::AdapterError::Rejected(
            "Agent open plan does not match the admitted worktree and home request".into(),
        ));
    }

    let home = render_agent_home(request, config)?;
    let launch = render_launch(&AgentOpenRequest::new(
        &request.operation_id,
        request.options.clone(),
        None,
    ))?;
    Ok(v4::OpenAgentCompletePayload {
        rt_op_id: request.operation_id.clone(),
        resources: v4::AgentResourcePlan {
            agent_id: home.agent_id,
            worktree,
            base,
            files: home.files,
            symlinks: home.symlinks,
            skills: home.skills,
        },
        launch: v4::AgentProcessPlan {
            program: launch.program,
            args: launch.args,
            env: launch.env,
        },
    })
}

fn matches_worktree_branch(name: &str, branch: &str) -> bool {
    branch
        .strip_prefix(&format!("cma/{name}-"))
        .is_some_and(crate::provider_finality::digest)
}

fn is_lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

mod adapter;

#[cfg(test)]
#[path = "golden_tests.rs"]
mod tests;

#[cfg(test)]
mod attachments_tests;

#[cfg(test)]
mod stale_turn_tests;

#[cfg(test)]
mod termination_tests;

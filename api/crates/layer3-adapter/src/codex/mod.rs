//! Codex-specific configuration, home layout, and bridge launch.

mod config;
mod construction;
pub(crate) mod deliverable_output {
    pub(crate) use cma_sandbox_contract::codex::deliverable_output::{
        failure_summary, is_failed_deliverable,
    };
}
pub use construction::{CodexAdapter, CodexSandboxSpec};
mod filesystem;
mod home;
mod hosted_runtime;
mod recovery;
use hosted_runtime::CodexRuntime;

use std::sync::Arc;

use tokio::sync::mpsc;

pub use cma_sandbox_contract::codex::connections::{
    CODEX_SUBSCRIPTION_CONNECTION, CONNECTION_SERVICES, PUBLIC_CODEX_SERVICE,
};
pub use config::{render_config, CodexConfig};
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

/// Render the admitted Agent home and bridge startup in one v4 open payload.
// formal: blocked — Render the admitted home and launch. | SHA-256 and provider rendering | cma_runtime_wire::open_agent_plan::open_agent_plan_admission checks the actual key, digest and Worktree path before either render. | codex::tests::agent_resources::open_agent_plan_renders_the_admitted_home_and_worktree
pub fn render_open_agent_plan(
    request: &AgentHomeRequest,
    worktree: v4::WorktreeTarget,
    base: String,
    config: &CodexConfig,
) -> crate::Result<v4::OpenAgentCompletePayload> {
    use cma_runtime_wire::open_agent_plan::{open_agent_plan_admission, OpenAgentPlanAdmission};

    let expected_worktree = format!(
        "{}/{}/.worktrees/{}",
        crate::DEFAULT_HOME_DIRECTORY,
        worktree.workspace,
        worktree.name,
    );
    let mut computed = None;
    loop {
        let digests = computed
            .as_deref()
            .map(|computed| (request.request_sha256.as_str(), computed));
        match open_agent_plan_admission(
            &request.operation_id,
            digests,
            &request.options.working_directory,
            &expected_worktree,
        ) {
            OpenAgentPlanAdmission::ReadDigest => computed = Some(request.computed_sha256()),
            OpenAgentPlanAdmission::Render => break,
            OpenAgentPlanAdmission::Refuse => {
                return Err(crate::AdapterError::Rejected(
                    "Agent open plan does not match the admitted worktree and home request".into(),
                ));
            }
        }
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

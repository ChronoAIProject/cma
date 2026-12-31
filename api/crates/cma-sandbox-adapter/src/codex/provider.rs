//! Codex-specific provider rendering for one admitted Agent Open plan.

use cma_runtime_wire::{
    agent::{AgentHomeRequest, AgentOpenRequest},
    provider_finality::digest,
    runtime::DEFAULT_HOME_DIRECTORY,
    runtime_failure::WireValueError,
    wire::v4,
};

use super::{
    config::CodexConfig,
    home::{render_agent_home, render_launch},
    prepared_paths::{codex_open_binding, prepared_worktree_path},
};

/// Render the admitted Agent home and bridge startup in one v4 open payload.
// formal: core — Bind the issued Home request and checked Worktree before rendering the unchanged Open payload. | codex::prepared_paths::codex_open_binding
pub fn render_open_agent_plan(
    request: &AgentHomeRequest,
    worktree: v4::WorktreeTarget,
    base: String,
    config: &CodexConfig,
) -> Result<v4::OpenAgentCompletePayload, WireValueError> {
    let expected_worktree =
        prepared_worktree_path(DEFAULT_HOME_DIRECTORY, &worktree.workspace, &worktree.name);
    if !digest(&request.operation_id)
        || !codex_open_binding(
            &request.request_sha256,
            &request.computed_sha256(),
            &request.options.working_directory,
            &expected_worktree,
        )
    {
        return Err(WireValueError::Rejected(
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

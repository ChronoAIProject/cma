//! Provision an Agent under an authenticated existing Workspace.

use std::future::Future;

use layer2_core::AgentId;

use crate::{
    existing_sandbox_driver::ExistingSandboxProgress,
    existing_workspace_agent_rules::{workspace_agent_route, WorkspaceAgentRoute},
    lifecycle_authority_rules::lifecycle_retained_parent,
};

const PREPARATION_EVENTS: [ExistingSandboxProgress; 7] = [
    ("sandbox_ready", "running", "Checking the selected Sandbox"),
    ("sandbox_ready", "ready", "Selected Sandbox is ready"),
    (
        "workspace_runtime",
        "running",
        "Checking the selected workspace",
    ),
    ("workspace_runtime", "ready", "Selected workspace is ready"),
    (
        "key_scope_ready",
        "running",
        "Checking Agent key permissions",
    ),
    (
        "key_scope_ready",
        "ready",
        "Agent inherits the existing Sandbox key permissions",
    ),
    ("agent_startup", "running", "Starting your Agent"),
];

#[derive(Debug, PartialEq, Eq)]
pub enum ExistingWorkspaceAgentError<E> {
    OriginalSandboxChanged,
    Refused(E),
}

// formal: blocked — Bind the original Sandbox before marking it, preserve the original progress order, read the actual recorded Agent or create once, and wait for that same Agent. | MongoDB and authenticated Agent callbacks | lifecycle_retained_parent, workspace_agent_route | lifecycle_readiness::existing_workspace_keeps_original_agent_path_and_order
pub async fn provision_existing_workspace_agent<E, Mark, Report, Read, Create, Record, Wait>(
    parents: (Option<&str>, &str),
    recorded_agent: Option<&str>,
    mark_sandbox: impl FnOnce() -> Mark,
    mut report: impl FnMut(ExistingSandboxProgress) -> Report,
    read_existing: impl FnOnce(AgentId) -> Read,
    (create_agent, mark_agent): (impl FnOnce() -> Create, impl FnOnce(AgentId) -> Record),
    wait: impl FnOnce(AgentId) -> Wait,
) -> Result<AgentId, ExistingWorkspaceAgentError<E>>
where
    Mark: Future<Output = Result<(), E>>,
    Report: Future<Output = Result<(), E>>,
    Read: Future<Output = Result<AgentId, E>>,
    Create: Future<Output = Result<AgentId, E>>,
    Record: Future<Output = Result<(), E>>,
    Wait: Future<Output = Result<(), E>>,
{
    use ExistingWorkspaceAgentError::Refused;

    if !lifecycle_retained_parent(parents.0, parents.1) {
        return Err(ExistingWorkspaceAgentError::OriginalSandboxChanged);
    }
    mark_sandbox().await.map_err(Refused)?;
    for event in PREPARATION_EVENTS {
        report(event).await.map_err(Refused)?;
    }
    let agent_id = match workspace_agent_route(recorded_agent) {
        WorkspaceAgentRoute::Read(id) => read_existing(AgentId(id.to_owned()))
            .await
            .map_err(Refused)?,
        WorkspaceAgentRoute::Create => {
            let id = create_agent().await.map_err(Refused)?;
            mark_agent(id.clone()).await.map_err(Refused)?;
            id
        }
    };
    wait(agent_id.clone()).await.map_err(Refused)?;
    report(("agent_startup", "ready", "Your Agent is ready"))
        .await
        .map_err(Refused)?;
    Ok(agent_id)
}

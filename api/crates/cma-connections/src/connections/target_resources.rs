use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_types::{AgentId, Caller, SandboxId, ServiceId, SubjectId, WorkspaceId};
use layer2_core::profiles::SandboxProfileContent;

use super::ConnectionError;
use crate::rules::{connection_target_record_visible, ConnectionTargetRecord};

/// Stored Sandbox authority needed to report connection requirements.
pub struct ConnectionSandboxFacts {
    pub owner: SubjectId,
    pub status: SandboxStatus,
    pub profile: SandboxProfileContent,
    pub grants: Vec<ServiceId>,
}

pub struct ConnectionWorkspaceFacts {
    pub owner: SubjectId,
    pub sandbox: SandboxId,
    pub removed: bool,
}

pub struct ConnectionAgentFacts {
    pub owner: SubjectId,
    pub sandbox: SandboxId,
    pub status: AgentStatus,
}

#[async_trait::async_trait]
pub trait ConnectionResourceLookup: Send + Sync {
    async fn sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<ConnectionSandboxFacts>, ConnectionError>;

    async fn workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<ConnectionWorkspaceFacts>, ConnectionError>;

    async fn agent(&self, id: &AgentId) -> Result<Option<ConnectionAgentFacts>, ConnectionError>;
}

// formal: core — Resolve the exact visible Sandbox before returning its allowed connection services. | rules::connection_target_record_visible
pub(super) async fn sandbox_services(
    resources: &dyn ConnectionResourceLookup,
    caller: &Caller,
    id: &SandboxId,
) -> Result<Vec<ServiceId>, ConnectionError> {
    let sandbox = resources
        .sandbox(id)
        .await?
        .filter(|sandbox| {
            connection_target_record_visible(
                ConnectionTargetRecord::Sandbox(sandbox.status as u8),
                sandbox.owner.as_str(),
                caller.subject.as_str(),
            )
        })
        .ok_or(ConnectionError::NotFound)?;
    Ok(sandbox
        .profile
        .connection_services_for_grants(&sandbox.grants))
}

// formal: core — Require the exact live Workspace owner before reading its Sandbox. | rules::connection_target_record_visible
pub(super) async fn workspace_services(
    resources: &dyn ConnectionResourceLookup,
    caller: &Caller,
    id: &WorkspaceId,
) -> Result<Vec<ServiceId>, ConnectionError> {
    let workspace = resources
        .workspace(id)
        .await?
        .filter(|workspace| {
            connection_target_record_visible(
                ConnectionTargetRecord::Workspace {
                    removed: workspace.removed,
                },
                workspace.owner.as_str(),
                caller.subject.as_str(),
            )
        })
        .ok_or(ConnectionError::NotFound)?;
    sandbox_services(resources, caller, &workspace.sandbox).await
}

// formal: core — Require the exact visible Agent owner before reading its Sandbox. | rules::connection_target_record_visible
pub(super) async fn agent_services(
    resources: &dyn ConnectionResourceLookup,
    caller: &Caller,
    id: &AgentId,
) -> Result<Vec<ServiceId>, ConnectionError> {
    let agent = resources
        .agent(id)
        .await?
        .filter(|agent| {
            connection_target_record_visible(
                ConnectionTargetRecord::Agent(agent.status as u8),
                agent.owner.as_str(),
                caller.subject.as_str(),
            )
        })
        .ok_or(ConnectionError::NotFound)?;
    sandbox_services(resources, caller, &agent.sandbox).await
}

#[cfg(test)]
#[path = "targets_resource_tests.rs"]
pub(super) mod tests;

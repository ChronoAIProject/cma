//! Lower resource operations used by the binding workflow.

use super::{BindingConversation, ProviderBinding};
use crate::profiles::{AgentProfileRevision, SandboxProfileRevision, WorkspaceProfileRevision};
use crate::sandbox::{
    Agent, AgentService, AgentServiceError, Sandbox, SandboxService, SandboxServiceError,
    Workspace, WorkspaceService, WorkspaceServiceError,
};
use crate::SandboxId;
use std::sync::Arc;

pub struct BindingResources {
    pub sandboxes: Arc<SandboxService>,
    pub workspaces: Arc<WorkspaceService>,
    pub agents: Arc<AgentService>,
}

impl BindingResources {
    // formal: no decision — Forward the observed binding and profile to Sandbox admission.
    pub async fn create_sandbox(
        &self,
        binding: &ProviderBinding,
        revision: &SandboxProfileRevision,
    ) -> Result<Sandbox, SandboxServiceError> {
        self.sandboxes.create_for_binding(binding, revision).await
    }

    // formal: no decision — Forward the observed binding and target to Sandbox retirement.
    pub async fn retire_sandbox(
        &self,
        binding: &ProviderBinding,
        id: &SandboxId,
    ) -> Result<bool, SandboxServiceError> {
        self.sandboxes.retire_for_binding(binding, id).await
    }

    // formal: no decision — Forward the observed binding and profile to Workspace admission.
    pub async fn create_workspace(
        &self,
        binding: &ProviderBinding,
        revision: &WorkspaceProfileRevision,
    ) -> Result<Workspace, WorkspaceServiceError> {
        self.workspaces.create_for_binding(binding, revision).await
    }

    // formal: no decision — Forward the observed binding, conversation and profile to Agent admission.
    pub async fn create_agent(
        &self,
        binding: &ProviderBinding,
        conversation: &BindingConversation,
        revision: &AgentProfileRevision,
    ) -> Result<Agent, AgentServiceError> {
        self.agents
            .create_for_binding(binding, conversation, revision)
            .await
    }

    // formal: no decision — Forward the observed conversation to Agent retirement.
    pub async fn retire_agent(
        &self,
        conversation: &BindingConversation,
    ) -> Result<bool, AgentServiceError> {
        self.agents.retire_for_binding(conversation).await
    }
}

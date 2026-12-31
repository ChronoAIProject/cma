use std::future::Future;

use layer2_core::trigger_domain::LaunchInitiation;

use super::{
    agent_service_error, sandbox_service_error, workspace_service_error, AgentId,
    AgentServiceError, Caller, Capability, CreateAgent, CreateSandbox, CreateWorkspace,
    LaunchResourceEffect, LaunchResourceError, SandboxId, SandboxServiceError,
    ServiceLaunchResourceDriver, WorkspaceId, WorkspaceServiceError,
};

pub(super) trait LaunchEffectProvider: Sync {
    fn create_sandbox(
        &self,
        caller: &Caller,
        authority: Capability,
        request: CreateSandbox,
    ) -> impl Future<Output = Result<SandboxId, SandboxServiceError>> + Send;

    fn revive_sandbox(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        launch_id: &str,
        reused: bool,
    ) -> impl Future<Output = Result<SandboxId, SandboxServiceError>> + Send;

    fn repair_sandbox_service_grant(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        launch_id: &str,
    ) -> impl Future<Output = Result<SandboxId, SandboxServiceError>> + Send;

    fn create_workspace(
        &self,
        caller: &Caller,
        authority: Capability,
        sandbox_id: &SandboxId,
        request: CreateWorkspace,
        launch_id: String,
    ) -> impl Future<Output = Result<WorkspaceId, WorkspaceServiceError>> + Send;

    fn create_agent(
        &self,
        caller: &Caller,
        authority: Capability,
        workspace_id: &WorkspaceId,
        request: CreateAgent,
        reuse_existing: bool,
        initiation: Option<LaunchInitiation>,
    ) -> impl Future<Output = Result<AgentId, AgentServiceError>> + Send;
}

impl LaunchEffectProvider for ServiceLaunchResourceDriver {
    // formal: no decision — Call Sandbox admission with the supplied values and project its ID.
    async fn create_sandbox(
        &self,
        caller: &Caller,
        authority: Capability,
        request: CreateSandbox,
    ) -> Result<SandboxId, SandboxServiceError> {
        self.sandboxes
            .create_for_launch(caller, authority, request)
            .await
            .map(|sandbox| sandbox.id)
    }

    // formal: no decision — Forward the exact revive request and project the returned Sandbox ID.
    async fn revive_sandbox(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        launch_id: &str,
        reused: bool,
    ) -> Result<SandboxId, SandboxServiceError> {
        self.sandboxes
            .revive_for_launch(caller, sandbox_id, launch_id, reused)
            .await
            .map(|outcome| outcome.sandbox.id)
    }

    // formal: no decision — Forward the exact service-grant repair and project the returned Sandbox ID.
    async fn repair_sandbox_service_grant(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        launch_id: &str,
    ) -> Result<SandboxId, SandboxServiceError> {
        self.sandboxes
            .repair_service_grant_for_launch(caller, sandbox_id, launch_id)
            .await
            .map(|outcome| outcome.sandbox.id)
    }

    // formal: no decision — Call Workspace admission with the supplied values and project its ID.
    async fn create_workspace(
        &self,
        caller: &Caller,
        authority: Capability,
        sandbox_id: &SandboxId,
        request: CreateWorkspace,
        launch_id: String,
    ) -> Result<WorkspaceId, WorkspaceServiceError> {
        self.workspaces
            .create_for_launch(caller, authority, sandbox_id, request, launch_id)
            .await
            .map(|workspace| workspace.id)
    }

    // formal: no decision — Forward attributed Agent admission and project the returned Agent ID.
    async fn create_agent(
        &self,
        caller: &Caller,
        authority: Capability,
        workspace_id: &WorkspaceId,
        request: CreateAgent,
        reuse_existing: bool,
        initiation: Option<LaunchInitiation>,
    ) -> Result<AgentId, AgentServiceError> {
        self.agents
            .create_or_reuse_for_attributed_launch(
                caller,
                authority,
                workspace_id,
                request,
                reuse_existing,
                initiation,
            )
            .await
            .map(|agent| agent.id)
    }
}

// formal: core — Await the supplied effect's provider and apply the exact typed refusal mapping. | rules::worker_sandbox_failure
pub(super) async fn dispatch_effect(
    provider: &impl LaunchEffectProvider,
    effect: LaunchResourceEffect,
) -> Result<String, LaunchResourceError> {
    match effect {
        LaunchResourceEffect::CreateSandbox {
            caller,
            authority,
            request,
        } => provider
            .create_sandbox(&caller, authority, request)
            .await
            .map(|id| id.to_string())
            .map_err(sandbox_service_error),
        LaunchResourceEffect::ReviveSandbox {
            caller,
            sandbox_id,
            launch_id,
            reused,
        } => provider
            .revive_sandbox(&caller, &sandbox_id, &launch_id, reused)
            .await
            .map(|id| id.to_string())
            .map_err(sandbox_service_error),
        LaunchResourceEffect::RepairSandboxServiceGrant {
            caller,
            sandbox_id,
            launch_id,
        } => provider
            .repair_sandbox_service_grant(&caller, &sandbox_id, &launch_id)
            .await
            .map(|id| id.to_string())
            .map_err(sandbox_service_error),
        LaunchResourceEffect::CreateWorkspace {
            caller,
            authority,
            sandbox_id,
            request,
            launch_id,
        } => provider
            .create_workspace(&caller, authority, &sandbox_id, request, launch_id)
            .await
            .map(|id| id.to_string())
            .map_err(workspace_service_error),
        LaunchResourceEffect::CreateAgent {
            caller,
            authority,
            workspace_id,
            request,
            reuse_existing,
            initiation,
        } => provider
            .create_agent(
                &caller,
                authority,
                &workspace_id,
                request,
                reuse_existing,
                initiation.map(|initiation| *initiation),
            )
            .await
            .map(|id| id.to_string())
            .map_err(agent_service_error),
    }
}

#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;

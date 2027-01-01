//! Contextual creation retains the selected Workspace and its Sandbox key scope.
use super::*;
use cma_sandbox_ops::existing_sandbox_driver::{observe_existing_sandbox, ExistingSandboxError};
use cma_sandbox_ops::existing_workspace_agent_driver::{
    provision_existing_workspace_agent, ExistingWorkspaceAgentError,
};
use cma_sandbox_ops::existing_workspace_agent_rules::{
    workspace_failure_route, WorkspaceFailureRoute, WorkspaceServiceFailure,
};
use cma_sandbox_ops::lifecycle_provision_rules::lifecycle_inherited_scope;
use layer2_core::sandbox::{Sandbox, Workspace};
use layer2_core::WorkspaceId;

impl InlineAgentLifecycle {
    // formal: core — Forward the original caller, actor and profile behavior to the actual authorization. | existing_sandbox_driver::observe_existing_sandbox
    pub(super) async fn contextual_workspace(
        &self,
        caller: &Caller,
        actor: Option<&layer2_core::resource_access::ResourceActor>,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<(Workspace, Sandbox), AgentLifecycleProvisioningError> {
        self.contextual_workspace_for(caller, actor, request, LifecycleBehavior::PromptRepository)
            .await
    }

    // formal: blocked — Read the original Workspace and Sandbox under actor-aware authorization before checking the exact inherited scopes. | Agent service | observe_existing_sandbox, lifecycle_inherited_scope | lifecycle_readiness::existing_workspace_keeps_original_agent_path_and_order
    async fn contextual_workspace_for(
        &self,
        caller: &Caller,
        actor: Option<&layer2_core::resource_access::ResourceActor>,
        request: &AgentLifecycleCreateRequest,
        behavior: LifecycleBehavior,
    ) -> Result<(Workspace, Sandbox), AgentLifecycleProvisioningError> {
        let (workspace, sandbox) = observe_existing_sandbox(
            request.workspace_id.as_deref(),
            request.machine_included,
            |id| async move {
                self.agents
                    .authorize_lifecycle_workspace(caller, actor, &WorkspaceId(id.clone()))
                    .await
                    .map_err(|error| contextual_error(error, &id))
            },
        )
        .await
        .map_err(|error| match error {
            ExistingSandboxError::Missing => {
                AgentLifecycleProvisioningError::Invalid("workspace_id is required".into())
            }
            ExistingSandboxError::Refused(error) => error,
            ExistingSandboxError::MachineConflict => AgentLifecycleProvisioningError::Conflict(
                "Machine Included requires a new Sandbox; existing Sandbox images are immutable"
                    .into(),
            ),
        })?;
        validate_scopes_for(request, &sandbox.credential.effective_reaches(), behavior)?;
        Ok((workspace, sandbox))
    }

    // formal: blocked — Bind original authenticated and fenced Agent effects and preserve the recorded lineage. | Agent service and MongoDB | provision_existing_workspace_agent, validate_recorded_agent | lifecycle_readiness::existing_workspace_keeps_original_agent_path_and_order
    pub(super) async fn provision_in_workspace(
        &self,
        caller: &Caller,
        input: &ProvisionInput,
    ) -> Result<String, AgentLifecycleProvisioningError> {
        // Repeat authorization after every restart, before profile mutation.
        let (workspace, sandbox) = self
            .contextual_workspace_for(caller, input.actor.as_ref(), &input.request, input.behavior)
            .await?;
        let agent_id = provision_existing_workspace_agent(
            (input.existing_sandbox_id.as_deref(), sandbox.id.as_str()),
            input.existing_agent_id.as_deref(),
            || async {
                self.operations
                    .mark_sandbox(&input.lease, sandbox.id.as_str())
                    .await
                    .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
            },
            |(phase, status, message)| self.progress(&input.lease, phase, status, message),
            |id| {
                let (sandbox_id, workspace_id) = (&sandbox.id, &workspace.id);
                async move {
                    let agent = self.agents.read(caller, &id).await.map_err(agent_error)?;
                    validate_recorded_agent(&agent, sandbox_id, workspace_id, &input.lease.id)?;
                    Ok(agent.id)
                }
            },
            (
                || async {
                    let profile = validation::agent_content_for(
                        &input.request.profile.clone().unwrap_or_default(),
                        input.behavior,
                    )?;
                    let profiles = self.lifecycle_profiles(&caller.subject, &input.lease);
                    let revision = profiles
                        .create_agent_for_owner(
                            &caller.subject,
                            &format!("agent-manager:{}:agent", input.key),
                            input.request.name.clone(),
                            "Inline Agent Manager configuration".into(),
                            profile,
                        )
                        .await
                        .map_err(validation::profile_error)?;
                    // AgentService checks current ownership/readiness again and its
                    // transactional admission preserves one Agent/worktree per origin.
                    let agent = self
                        .agents
                        .create_lifecycle_agent(
                            caller,
                            input.actor.as_ref(),
                            &workspace.id,
                            CreateAgent {
                                profile: layer2_core::profiles::AgentProfileRef::new(
                                    revision.profile_id,
                                    revision.revision,
                                ),
                                title: validation::initial_title(&input.request),
                                first_message: input.first_message.clone(),
                                origin: AgentOrigin::Lifecycle {
                                    operation_id: input.lease.id.clone(),
                                },
                            },
                            layer2_core::sandbox::FirstMessagePreparation {
                                purpose: validation::first_message_purpose(&input.request),
                                desktop: input.request.desktop,
                            },
                            self.child_admission_token(&input.lease),
                        )
                        .await
                        .map_err(|error| contextual_error(error, workspace.id.as_str()))?;
                    Ok(agent.id)
                },
                |id| async move {
                    self.operations
                        .mark_agent(&input.lease, id.as_str())
                        .await
                        .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
                },
            ),
            |id| async move {
                self.wait_for_prepared_agent(caller, &id, &input.lease, input.request.desktop)
                    .await
            },
        )
        .await
        .map_err(|error| match error {
            ExistingWorkspaceAgentError::OriginalSandboxChanged => {
                AgentLifecycleProvisioningError::Conflict(
                    "the selected workspace changed its Sandbox".into(),
                )
            }
            ExistingWorkspaceAgentError::Refused(error) => error,
        })?;
        Ok(agent_id.to_string())
    }
}

// formal: blocked — Translate the original contextual Workspace and Agent result into its public disposition. | Agent service and REST | workspace_failure_route | lifecycle_readiness::contextual_workspace_failure_keeps_original_error
fn contextual_error(
    error: layer2_core::sandbox::AgentServiceError,
    workspace: &str,
) -> AgentLifecycleProvisioningError {
    use layer2_core::sandbox::AgentServiceError as Error;
    let evidence = match error {
        Error::WorkspaceNotFound => WorkspaceServiceFailure::MissingWorkspace,
        Error::NotFound => WorkspaceServiceFailure::MissingAgent,
        Error::WorkspaceNotReady => WorkspaceServiceFailure::WorkspaceNotReady(error),
        Error::SandboxNotReady => WorkspaceServiceFailure::SandboxNotReady(error),
        Error::LimitReached { .. } => WorkspaceServiceFailure::LimitReached(error),
        Error::Connection(error) => WorkspaceServiceFailure::Connection(error),
        error @ (Error::Forbidden
        | Error::ProfileNotFound
        | Error::CapabilityUnsupported { .. }
        | Error::RestartRuntimeUnsupported
        | Error::RestartTurnUnsettled
        | Error::CreationConflict
        | Error::StatusConflict { .. }
        | Error::WorkConflict { .. }
        | Error::StopReasonConflict
        | Error::ControlConflict
        | Error::WorktreeRecoveryConflict
        | Error::LogCapacityExceeded
        | Error::Budget(_)
        | Error::AdmissionPaused
        | Error::ModelFundingUnsupported
        | Error::InvalidRequest(_)
        | Error::Corrupt(_)
        | Error::Unavailable(_)) => WorkspaceServiceFailure::Other(error),
    };
    match workspace_failure_route(evidence) {
        WorkspaceFailureRoute::Forbidden => AgentLifecycleProvisioningError::Forbidden,
        WorkspaceFailureRoute::Conflict(error) => {
            AgentLifecycleProvisioningError::Conflict(error.to_string())
        }
        WorkspaceFailureRoute::Connect(error) => {
            validation::connection_error(error, json!({"type":"workspace","id":workspace}))
        }
        WorkspaceFailureRoute::Delegate(error) => agent_error(error),
    }
}

// formal: core — Bind the original prompt-repository behavior and consumed inherited set. | lifecycle_provision_rules::lifecycle_inherited_scope
pub(super) fn validate_scopes(
    request: &AgentLifecycleCreateRequest,
    inherited: &[layer2_core::ServiceId],
) -> Result<(), AgentLifecycleProvisioningError> {
    validate_scopes_for(request, inherited, LifecycleBehavior::PromptRepository)
}

// formal: blocked — Decode only the same supplied profile data and compare its entire effective service set. | REST request types | lifecycle_inherited_scope | lifecycle_readiness::existing_workspace_keeps_original_agent_path_and_order
fn validate_scopes_for(
    request: &AgentLifecycleCreateRequest,
    inherited: &[layer2_core::ServiceId],
    behavior: LifecycleBehavior,
) -> Result<(), AgentLifecycleProvisioningError> {
    let requested = validation::services_for(
        &request.profile.clone().unwrap_or_default().permissions,
        behavior,
    )?;
    let requested: Vec<_> = requested
        .iter()
        .map(layer2_core::ServiceId::as_str)
        .collect();
    let inherited: Vec<_> = inherited
        .iter()
        .map(layer2_core::ServiceId::as_str)
        .collect();
    if !lifecycle_inherited_scope(&requested, &inherited) {
        return Err(AgentLifecycleProvisioningError::Invalid("an Agent in an existing Workspace inherits its Sandbox key scope; additional services require updating that Sandbox first".into()));
    }
    Ok(())
}

#[cfg(test)]
#[path = "agent_lifecycle_workspace_tests.rs"]
pub(super) mod tests;

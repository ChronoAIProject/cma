use std::sync::Arc;

use crate::rules::{
    driver_failure, launch_lookup, worker_agent_service_failure, worker_connection_failure,
    worker_profile_reference_matches, worker_resolution_failure, worker_sandbox_failure,
    worker_workspace_failure, AgentDriverFailure, ConnectionLookupFailure, DriverFailureKind,
    ResolutionFailure, SandboxDriverFailure, WorkspaceDriverFailure,
};

use layer2_core::profiles::{AgentProfileStore, SandboxProfileStore, WorkspaceProfileStore};
use layer2_core::sandbox::store::{AgentStore, SandboxStore, WorkspaceStore};
use layer2_core::sandbox::{
    Agent, AgentService, AgentServiceError, CreateAgent, CreateSandbox, CreateWorkspace, Sandbox,
    SandboxService, SandboxServiceError, Workspace, WorkspaceService, WorkspaceServiceError,
};
use layer2_core::trigger_domain::{
    LaunchContextReader, LaunchEffectKind, LaunchResolutionError, ResolvedTriggerProfiles,
    ServiceConnectionBroker, ServiceConnectionError, ServiceRequirement, TriggerId,
    TriggerRevision, TriggerStore, TriggerStoreError, TriggerTarget,
};
use layer2_core::{
    AgentId, Caller, Capability, PlatformSettingsService, SandboxId, ServiceId, SubjectId,
    WorkspaceId,
};

pub trait LaunchResourceStore:
    SandboxStore + WorkspaceStore + AgentStore + LaunchContextReader
{
}

impl<T> LaunchResourceStore for T where
    T: SandboxStore + WorkspaceStore + AgentStore + LaunchContextReader
{
}

pub trait LaunchProfileStore:
    SandboxProfileStore + WorkspaceProfileStore + AgentProfileStore
{
}

impl<T> LaunchProfileStore for T where
    T: SandboxProfileStore + WorkspaceProfileStore + AgentProfileStore
{
}

mod effect;
pub use effect::LaunchResourceEffect;
mod validation;
use validation::validate_profile_digests;

pub use crate::rules::LaunchResourceError;

#[async_trait::async_trait]
pub trait LaunchResourceDriver: Send + Sync {
    async fn trigger_revision(
        &self,
        trigger_id: &TriggerId,
        digest: &str,
    ) -> Result<Option<TriggerRevision>, LaunchResourceError>;

    // formal: no decision — Return the fixed observation for drivers that do not provide an erasure lookup.
    async fn trigger_publisher_erased(
        &self,
        _launch: &layer2_core::trigger_domain::Launch,
    ) -> Result<bool, LaunchResourceError> {
        Ok(false)
    }

    async fn frozen_profiles(
        &self,
        target: &TriggerTarget,
    ) -> Result<ResolvedTriggerProfiles, LaunchResourceError>;

    async fn orchestration_paused(&self) -> Result<bool, LaunchResourceError>;

    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, LaunchResourceError>;

    async fn sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, LaunchResourceError>;
    async fn workspace(&self, id: &WorkspaceId) -> Result<Option<Workspace>, LaunchResourceError>;
    async fn agent(&self, id: &AgentId) -> Result<Option<Agent>, LaunchResourceError>;
    // formal: no decision — Return the fixed retryable refusal for drivers without retained-admission lookup.
    async fn admitted_trigger_agent(
        &self,
        _launch: &layer2_core::trigger_domain::Launch,
    ) -> Result<Option<Agent>, LaunchResourceError> {
        Err(LaunchResourceError::retryable(
            "launch_recovery_unavailable",
            "The committed Launch Agent could not be read",
        ))
    }

    async fn matching_workspace(
        &self,
        owner: &SubjectId,
        sandbox_id: &SandboxId,
        profile_id: &layer2_core::WorkspaceProfileId,
    ) -> Result<Option<Workspace>, LaunchResourceError>;

    async fn apply(&self, effect: LaunchResourceEffect) -> Result<String, LaunchResourceError>;
}

pub struct ServiceLaunchResourceDriver {
    definitions: Arc<dyn TriggerStore>,
    profiles: Arc<dyn LaunchProfileStore>,
    resources: Arc<dyn LaunchResourceStore>,
    settings: Arc<PlatformSettingsService>,
    connections: Arc<dyn ServiceConnectionBroker>,
    sandboxes: Arc<SandboxService>,
    workspaces: Arc<WorkspaceService>,
    agents: Arc<AgentService>,
}

pub struct ServiceLaunchResourceDependencies {
    pub definitions: Arc<dyn TriggerStore>,
    pub profiles: Arc<dyn LaunchProfileStore>,
    pub resources: Arc<dyn LaunchResourceStore>,
    pub settings: Arc<PlatformSettingsService>,
    pub connections: Arc<dyn ServiceConnectionBroker>,
    pub sandboxes: Arc<SandboxService>,
    pub workspaces: Arc<WorkspaceService>,
    pub agents: Arc<AgentService>,
}

impl ServiceLaunchResourceDriver {
    // formal: no decision — Store the supplied dependencies in the corresponding service-driver fields.
    pub fn new(dependencies: ServiceLaunchResourceDependencies) -> Arc<Self> {
        Arc::new(Self {
            definitions: dependencies.definitions,
            profiles: dependencies.profiles,
            resources: dependencies.resources,
            settings: dependencies.settings,
            connections: dependencies.connections,
            sandboxes: dependencies.sandboxes,
            workspaces: dependencies.workspaces,
            agents: dependencies.agents,
        })
    }
}

#[async_trait::async_trait]
impl LaunchResourceDriver for ServiceLaunchResourceDriver {
    // formal: core — Forward the requested Trigger and digest, then map the exact store error. | rules::worker_resolution_failure
    async fn trigger_revision(
        &self,
        trigger_id: &TriggerId,
        digest: &str,
    ) -> Result<Option<TriggerRevision>, LaunchResourceError> {
        self.definitions
            .trigger_revision(trigger_id, digest)
            .await
            .map_err(trigger_error)
    }

    // formal: core — Forward the Launch's Trigger, revision and public identity to the erasure read. | rules::worker_resolution_failure
    async fn trigger_publisher_erased(
        &self,
        launch: &layer2_core::trigger_domain::Launch,
    ) -> Result<bool, LaunchResourceError> {
        self.definitions
            .trigger_publisher_erased(
                &launch.trigger_id,
                &launch.revision_digest,
                &launch.public_id,
            )
            .await
            .map_err(trigger_error)
    }

    // formal: core — Read the pinned profiles and use the exact reference rule before reusing any Workspace revision. | rules::worker_profile_reference_matches
    async fn frozen_profiles(
        &self,
        target: &TriggerTarget,
    ) -> Result<ResolvedTriggerProfiles, LaunchResourceError> {
        let (sandbox, workspace, agent) = tokio::try_join!(
            self.profiles.sandbox_profile_revision(
                &target.sandbox_profile.id,
                target.sandbox_profile.revision,
            ),
            self.profiles.workspace_profile_revision(
                &target.workspace_profile.id,
                target.workspace_profile.revision,
            ),
            self.profiles
                .agent_profile_revision(&target.agent_profile.id, target.agent_profile.revision,),
        )
        .map_err(profile_error)?;
        let sandbox = launch_lookup(sandbox, missing_frozen_profile())?;
        let workspace = launch_lookup(workspace, missing_frozen_profile())?;
        let agent = launch_lookup(agent, missing_frozen_profile())?;
        let mut sandbox_workspaces = Vec::with_capacity(sandbox.content.workspace_profiles.len());
        for reference in &sandbox.content.workspace_profiles {
            if worker_profile_reference_matches(
                (reference.id.as_str(), reference.revision),
                (workspace.profile_id.as_str(), workspace.revision),
            ) {
                sandbox_workspaces.push(workspace.clone());
                continue;
            }
            let observed = self
                .profiles
                .workspace_profile_revision(&reference.id, reference.revision)
                .await
                .map_err(profile_error)?;
            sandbox_workspaces.push(launch_lookup(observed, missing_frozen_profile())?);
        }
        validate_profile_digests(&sandbox, &sandbox_workspaces, &workspace, &agent)?;
        Ok(ResolvedTriggerProfiles {
            sandbox,
            sandbox_workspaces,
            workspace,
            agent,
        })
    }

    // formal: core — Read the stored pause flag and apply the fixed dependency refusal if the read fails. | rules::driver_failure
    async fn orchestration_paused(&self) -> Result<bool, LaunchResourceError> {
        self.settings
            .current()
            .await
            .map(|stored| stored.settings.triggers.orchestration_paused)
            .map_err(|_| dependency_unavailable())
    }

    // formal: core — Forward the original owner and services and apply the checked connection refusal. | rules::worker_connection_failure
    async fn requirements(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, LaunchResourceError> {
        self.connections
            .requirements(owner, services)
            .await
            .map_err(connection_error)
    }

    // formal: core — Read the original Sandbox ID and preserve the result through the store refusal rule. | rules::worker_resolution_failure
    async fn sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, LaunchResourceError> {
        self.resources.get_sandbox(id).await.map_err(resource_error)
    }

    // formal: core — Read the original Workspace ID and preserve the result through the store refusal rule. | rules::worker_resolution_failure
    async fn workspace(&self, id: &WorkspaceId) -> Result<Option<Workspace>, LaunchResourceError> {
        self.resources
            .get_workspace(id)
            .await
            .map_err(resource_error)
    }

    // formal: core — Read the original Agent ID and preserve the result through the store refusal rule. | rules::worker_resolution_failure
    async fn agent(&self, id: &AgentId) -> Result<Option<Agent>, LaunchResourceError> {
        self.resources.get_agent(id).await.map_err(resource_error)
    }

    // formal: core — Forward the supplied Launch to the retained Agent port and preserve its typed refusal. | rules::worker_resolution_failure
    async fn admitted_trigger_agent(
        &self,
        launch: &layer2_core::trigger_domain::Launch,
    ) -> Result<Option<Agent>, LaunchResourceError> {
        self.resources
            .admitted_trigger_agent(launch)
            .await
            .map_err(resolution_error)
    }

    // formal: core — Forward the owner and exact Sandbox and profile IDs and apply the retained-resource refusal. | rules::worker_resolution_failure
    async fn matching_workspace(
        &self,
        owner: &SubjectId,
        sandbox_id: &SandboxId,
        profile_id: &layer2_core::WorkspaceProfileId,
    ) -> Result<Option<Workspace>, LaunchResourceError> {
        self.resources
            .matching_workspace(owner, sandbox_id, profile_id)
            .await
            .map_err(resolution_error)
    }

    async fn apply(&self, effect: LaunchResourceEffect) -> Result<String, LaunchResourceError> {
        match effect {
            LaunchResourceEffect::CreateSandbox {
                caller,
                authority,
                request,
            } => self
                .sandboxes
                .create_for_launch(&caller, authority, request)
                .await
                .map(|sandbox| sandbox.id.to_string())
                .map_err(sandbox_service_error),
            LaunchResourceEffect::ReviveSandbox {
                caller,
                sandbox_id,
                launch_id,
                reused,
            } => self
                .sandboxes
                .revive_for_launch(&caller, &sandbox_id, &launch_id, reused)
                .await
                .map(|outcome| outcome.sandbox.id.to_string())
                .map_err(sandbox_service_error),
            LaunchResourceEffect::RepairSandboxServiceGrant {
                caller,
                sandbox_id,
                launch_id,
            } => self
                .sandboxes
                .repair_service_grant_for_launch(&caller, &sandbox_id, &launch_id)
                .await
                .map(|outcome| outcome.sandbox.id.to_string())
                .map_err(sandbox_service_error),
            LaunchResourceEffect::CreateWorkspace {
                caller,
                authority,
                sandbox_id,
                request,
                launch_id,
            } => self
                .workspaces
                .create_for_launch(&caller, authority, &sandbox_id, request, launch_id)
                .await
                .map(|workspace| workspace.id.to_string())
                .map_err(workspace_service_error),
            LaunchResourceEffect::CreateAgent {
                caller,
                authority,
                workspace_id,
                request,
                reuse_existing,
                initiation,
            } => self
                .agents
                .create_or_reuse_for_attributed_launch(
                    &caller,
                    authority,
                    &workspace_id,
                    request,
                    reuse_existing,
                    initiation.map(|initiation| *initiation),
                )
                .await
                .map(|agent| agent.id.to_string())
                .map_err(agent_service_error),
        }
    }
}

// formal: core — Project the exact error variant into the rule for retained-resource refusals. | rules::worker_resolution_failure
fn resolution_error(error: LaunchResolutionError) -> LaunchResourceError {
    let observation = match error {
        LaunchResolutionError::Unavailable(_) => ResolutionFailure::Unavailable,
        LaunchResolutionError::Corrupt(_) => ResolutionFailure::Corrupt,
    };
    worker_resolution_failure(observation)
}

// formal: core — Project unavailability and the other Trigger store errors into the existing exact refusal. | rules::worker_resolution_failure
fn trigger_error(error: TriggerStoreError) -> LaunchResourceError {
    let observation = match error {
        TriggerStoreError::Unavailable(_) => ResolutionFailure::Unavailable,
        _ => ResolutionFailure::Corrupt,
    };
    worker_resolution_failure(observation)
}

// formal: core — Project unavailability and the other profile store errors into the existing exact refusal. | rules::worker_resolution_failure
fn profile_error(error: layer2_core::profiles::ProfileStoreError) -> LaunchResourceError {
    let observation = match error {
        layer2_core::profiles::ProfileStoreError::Unavailable(_) => ResolutionFailure::Unavailable,
        _ => ResolutionFailure::Corrupt,
    };
    worker_resolution_failure(observation)
}

// formal: core — Project unavailability and the other resource store errors into the existing exact refusal. | rules::worker_resolution_failure
fn resource_error(error: layer2_core::sandbox::store::SandboxStoreError) -> LaunchResourceError {
    let observation = match error {
        layer2_core::sandbox::store::SandboxStoreError::Unavailable(_) => {
            ResolutionFailure::Unavailable
        }
        _ => ResolutionFailure::Corrupt,
    };
    worker_resolution_failure(observation)
}

// formal: core — Project the exact port error variant into the checked connection refusal. | rules::worker_connection_failure
fn connection_error(error: ServiceConnectionError) -> LaunchResourceError {
    let observation = match error {
        ServiceConnectionError::NotFound => ConnectionLookupFailure::NotFound,
        ServiceConnectionError::Refused => ConnectionLookupFailure::Refused,
        ServiceConnectionError::Unavailable(_) => ConnectionLookupFailure::Unavailable,
        ServiceConnectionError::Malformed(_) => ConnectionLookupFailure::Malformed,
    };
    worker_connection_failure(observation)
}

// formal: core — Project the observed Sandbox service outcome to its checked refusal. | rules::worker_sandbox_failure
fn sandbox_service_error(error: SandboxServiceError) -> LaunchResourceError {
    let observed = match error {
        SandboxServiceError::CredentialSetupRequired => {
            SandboxDriverFailure::CredentialSetupRequired
        }
        SandboxServiceError::GlobalCapacityReached => SandboxDriverFailure::GlobalCapacity,
        SandboxServiceError::Unavailable(_) => SandboxDriverFailure::Unavailable,
        SandboxServiceError::InvalidState => SandboxDriverFailure::InvalidState,
        SandboxServiceError::SandboxLimitReached { .. } => SandboxDriverFailure::Limit,
        _ => SandboxDriverFailure::Other,
    };
    worker_sandbox_failure(observed)
}

// formal: core — Project the observed Workspace service outcome to its checked refusal. | rules::worker_workspace_failure
fn workspace_service_error(error: WorkspaceServiceError) -> LaunchResourceError {
    let observed = match error {
        WorkspaceServiceError::Unavailable(_) => WorkspaceDriverFailure::Unavailable,
        WorkspaceServiceError::SandboxNotReady => WorkspaceDriverFailure::SandboxNotReady,
        WorkspaceServiceError::LimitReached { .. } => WorkspaceDriverFailure::Limit,
        _ => WorkspaceDriverFailure::Other,
    };
    worker_workspace_failure(observed)
}

// formal: core — Project the observed Agent service outcome to its checked refusal. | rules::worker_agent_service_failure
fn agent_service_error(error: AgentServiceError) -> LaunchResourceError {
    let observed = match error {
        AgentServiceError::Unavailable(_) => AgentDriverFailure::Unavailable,
        AgentServiceError::WorkspaceNotReady => AgentDriverFailure::WorkspaceNotReady,
        AgentServiceError::ControlConflict => AgentDriverFailure::ControlConflict,
        AgentServiceError::SandboxNotReady => AgentDriverFailure::SandboxNotReady,
        AgentServiceError::LimitReached { .. } => AgentDriverFailure::Limit,
        _ => AgentDriverFailure::Other,
    };
    worker_agent_service_failure(observed)
}

// formal: no decision — Construct the fixed terminal missing-profile refusal.
fn missing_frozen_profile() -> LaunchResourceError {
    driver_failure(DriverFailureKind::MissingFrozenProfile)
}

// formal: no decision — Construct the fixed retryable dependency refusal.
fn dependency_unavailable() -> LaunchResourceError {
    driver_failure(DriverFailureKind::DependencyUnavailable)
}

// formal: no decision — Construct the fixed terminal resource-data refusal.
fn resource_corrupt() -> LaunchResourceError {
    driver_failure(DriverFailureKind::ResourceCorrupt)
}

#[cfg(test)]
#[path = "driver_credential_tests.rs"]
mod credential_prerequisite_tests;

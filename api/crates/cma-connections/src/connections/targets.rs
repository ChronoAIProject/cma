use std::sync::Arc;

use layer2_core::{
    profiles::{ProfileVisibility, SandboxProfileRef, SandboxProfileStore},
    sandbox::{
        store::{AgentProvenanceStore, AgentStore, SandboxStore, WorkspaceStore},
        SandboxPolicySource, SandboxStatus,
    },
    trigger_domain::{LaunchStore, TriggerProfileReader, TriggerStore},
    AgentId, Caller, Capability, LaunchId, SandboxId, ServiceId, WorkspaceId,
};

use layer2_core::{sandbox::agent_access::AgentAccessError, SubjectId};

use serde::{Deserialize, Serialize};

use super::browser::ConnectionError;
use crate::github::GitHubBindingFacts;
use crate::rules::{self, LaunchGrantSource, TargetCapability};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConnectionTarget {
    SandboxProfile { profile: SandboxProfileRef },
    Sandbox { id: SandboxId },
    Workspace { id: WorkspaceId },
    Agent { id: AgentId },
    AgentAccessRequest { id: String },
    AgentServiceAccess { id: AgentId, services: Vec<String> },
    Launch { id: LaunchId },
}

#[derive(Default)]
pub struct RepositoryTarget {
    pub services: Vec<ServiceId>,
    pub binding: GitHubBindingFacts,
}

#[async_trait::async_trait]
pub trait ConnectionTargets: Send + Sync {
    async fn services(
        &self,
        caller: &Caller,
        target: &ConnectionTarget,
    ) -> Result<Vec<ServiceId>, ConnectionError>;

    async fn repository_target(
        &self,
        caller: &Caller,
        target: &ConnectionTarget,
    ) -> Result<RepositoryTarget, ConnectionError> {
        Ok(RepositoryTarget {
            services: self.services(caller, target).await?,
            ..Default::default()
        })
    }
}

#[async_trait::async_trait]
pub trait ConnectionSandboxStore:
    AgentProvenanceStore + AgentStore + SandboxStore + WorkspaceStore
{
    async fn access_request_connection_services(
        &self,
        owner: &SubjectId,
        id: &str,
    ) -> Result<Vec<ServiceId>, AgentAccessError>;
}

pub trait ConnectionProfileStore: SandboxProfileStore + TriggerProfileReader {}
impl<T: SandboxProfileStore + TriggerProfileReader> ConnectionProfileStore for T {}

pub trait ConnectionTriggerStore: TriggerStore + LaunchStore {}
impl<T: TriggerStore + LaunchStore> ConnectionTriggerStore for T {}

pub struct StoredConnectionTargets {
    pub sandbox_model: Arc<dyn ConnectionSandboxStore>,
    pub sandbox_profiles: Arc<dyn ConnectionProfileStore>,
    pub trigger_definitions: Arc<dyn ConnectionTriggerStore>,
    pub policy: Arc<dyn SandboxPolicySource>,
}

impl StoredConnectionTargets {
    async fn sandbox(
        &self,
        caller: &Caller,
        id: &SandboxId,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        let sandbox = self
            .sandbox_model
            .get_sandbox(id)
            .await
            .map_err(|_| ConnectionError::Unavailable)?
            .filter(|sandbox| {
                rules::visible_target(
                    sandbox.owner.as_str(),
                    caller.subject.as_str(),
                    sandbox.status != SandboxStatus::Retired,
                    false,
                )
            })
            .ok_or(ConnectionError::NotFound)?;
        Ok(sandbox
            .profile
            .content
            .connection_services_for_grants(&sandbox.credential.effective_reaches()))
    }

    async fn profile_services(
        &self,
        content: &layer2_core::profiles::SandboxProfileContent,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        let policy = self
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|_| ConnectionError::Unavailable)?;
        Ok(content.connection_services_for_grants(
            &content.credential_services(&policy.baseline_services),
        ))
    }
}

#[async_trait::async_trait]
impl ConnectionTargets for StoredConnectionTargets {
    async fn repository_target(
        &self,
        caller: &Caller,
        target: &ConnectionTarget,
    ) -> Result<RepositoryTarget, ConnectionError> {
        if let ConnectionTarget::AgentServiceAccess { id, services } = target {
            return scope::resolve(
                self.sandbox_model.as_ref(),
                self.policy.as_ref(),
                caller,
                id,
                services,
            )
            .await;
        }
        Ok(RepositoryTarget {
            services: self.services(caller, target).await?,
            ..Default::default()
        })
    }

    async fn services(
        &self,
        caller: &Caller,
        target: &ConnectionTarget,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        let capability = match target {
            ConnectionTarget::SandboxProfile { .. } => TargetCapability::CreateSandbox,
            ConnectionTarget::AgentAccessRequest { .. }
            | ConnectionTarget::AgentServiceAccess { .. } => TargetCapability::UseOwnSandboxes,
            ConnectionTarget::Sandbox { .. }
            | ConnectionTarget::Workspace { .. }
            | ConnectionTarget::Agent { .. }
            | ConnectionTarget::Launch { .. } => TargetCapability::AnyConnection,
        };
        require_capability(caller, capability)?;
        match target {
            ConnectionTarget::AgentServiceAccess { id, services } => scope::resolve(
                self.sandbox_model.as_ref(),
                self.policy.as_ref(),
                caller,
                id,
                services,
            )
            .await
            .map(|target| target.services),
            ConnectionTarget::AgentAccessRequest { id } => self
                .sandbox_model
                .access_request_connection_services(&caller.subject, id)
                .await
                .map_err(|error| match error {
                    layer2_core::sandbox::agent_access::AgentAccessError::NotFound => {
                        ConnectionError::NotFound
                    }
                    layer2_core::sandbox::agent_access::AgentAccessError::Conflict => {
                        ConnectionError::Changed
                    }
                    layer2_core::sandbox::agent_access::AgentAccessError::Forbidden => {
                        ConnectionError::Forbidden
                    }
                    _ => ConnectionError::Unavailable,
                }),
            ConnectionTarget::SandboxProfile { profile } => {
                let visible = self
                    .sandbox_profiles
                    .sandbox_profile(&profile.id)
                    .await
                    .map_err(|_| ConnectionError::Unavailable)?
                    .filter(|profile| {
                        rules::visible_target(
                            profile.owner.as_str(),
                            caller.subject.as_str(),
                            profile.retired_at.is_none(),
                            profile.visibility == ProfileVisibility::Public,
                        )
                    })
                    .ok_or(ConnectionError::NotFound)?;
                let revision = self
                    .sandbox_profiles
                    .sandbox_profile_revision(&visible.id, profile.revision)
                    .await
                    .map_err(|_| ConnectionError::Unavailable)?
                    .ok_or(ConnectionError::NotFound)?;
                self.profile_services(&revision.content).await
            }
            ConnectionTarget::Sandbox { id } => self.sandbox(caller, id).await,
            ConnectionTarget::Workspace { id } => {
                let workspace = self
                    .sandbox_model
                    .get_workspace(id)
                    .await
                    .map_err(|_| ConnectionError::Unavailable)?
                    .filter(|workspace| {
                        rules::visible_target(
                            workspace.owner.as_str(),
                            caller.subject.as_str(),
                            workspace.removed_at.is_none(),
                            false,
                        )
                    })
                    .ok_or(ConnectionError::NotFound)?;
                self.sandbox(caller, &workspace.sandbox_id).await
            }
            ConnectionTarget::Agent { id } => {
                let agent = self
                    .sandbox_model
                    .get_agent(id)
                    .await
                    .map_err(|_| ConnectionError::Unavailable)?
                    .filter(|agent| {
                        rules::visible_target(
                            agent.owner.as_str(),
                            caller.subject.as_str(),
                            agent.status != layer2_core::sandbox::AgentStatus::Deleted,
                            false,
                        )
                    })
                    .ok_or(ConnectionError::NotFound)?;
                self.sandbox(caller, &agent.sandbox_id).await
            }
            ConnectionTarget::Launch { id } => {
                let launch = self
                    .trigger_definitions
                    .launch(id, &caller.subject)
                    .await
                    .map_err(|_| ConnectionError::Unavailable)?
                    .ok_or(ConnectionError::NotFound)?;
                let (trigger, revision) = match rules::launch_grant_source(
                    launch.resolution.sandbox.id(),
                    &launch.trigger_id,
                    &launch.revision_digest,
                ) {
                    LaunchGrantSource::Sandbox(sandbox) => {
                        return self.sandbox(caller, sandbox).await
                    }
                    LaunchGrantSource::Profile { trigger, revision } => (trigger, revision),
                };
                let revision = self
                    .trigger_definitions
                    .trigger_revision(trigger, revision)
                    .await
                    .map_err(|_| ConnectionError::Unavailable)?
                    .ok_or(ConnectionError::NotFound)?;
                let profiles = self
                    .sandbox_profiles
                    .read_trigger_profiles(&revision.content.target)
                    .await
                    .map_err(|_| ConnectionError::Unavailable)?;
                self.profile_services(&profiles.sandbox.content).await
            }
        }
    }
}

// formal: blocked — The legacy layer2_core Authorization type supplies capability facts to the checked target policy. | mongo_scope_preflight_is_owner_bound_requires_baseline_and_never_grants
fn require_capability(
    caller: &Caller,
    capability: TargetCapability,
) -> Result<(), ConnectionError> {
    rules::target_capability(
        capability,
        caller.authorization.allows(Capability::CreateSandbox),
        caller.authorization.allows(Capability::UseOwnSandboxes),
        caller.authorization.allows(Capability::LaunchTriggers),
    )
}

#[path = "targets_scope.rs"]
pub(super) mod scope;

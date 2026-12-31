use std::sync::Arc;

pub use layer1_public::rest::repository_connection_facts::ConnectionTarget;
use layer1_public::rest::repository_connection_facts::GitHubBindingFacts;
use layer2_core::{
    profiles::{ProfileVisibility, SandboxProfileStore},
    sandbox::{
        store::{AgentProvenanceStore, AgentStore, SandboxStore, WorkspaceStore},
        AgentStatus, SandboxPolicySource, SandboxStatus,
    },
    trigger_domain::{LaunchStore, TriggerProfileReader, TriggerStore},
    Caller, Capability, SandboxId, ServiceId,
};

use layer2_core::{sandbox::agent_access::AgentAccessError, SubjectId};

use super::browser::ConnectionError;
use crate::rules::{
    self, ConnectionTargetKind, ConnectionTargetRecord, LaunchGrantSource, RepositoryTargetRoute,
    TargetCapability,
};

const _: () = assert!(SandboxStatus::Retired as u8 == rules::RETIRED_SANDBOX_TARGET_TAG);
const _: () = assert!(AgentStatus::Deleted as u8 == rules::DELETED_AGENT_TARGET_TAG);
const _: () = assert!(ProfileVisibility::Public as u8 == rules::PUBLIC_PROFILE_TARGET_TAG);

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

    // formal: no decision — Carry the delegated result and use the empty binding for a plain service lookup.
    async fn repository_target(
        &self,
        caller: &Caller,
        target: &ConnectionTarget,
    ) -> Result<RepositoryTarget, ConnectionError> {
        self.services(caller, target)
            .await
            .map(|services| RepositoryTarget {
                services,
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
    // formal: core — Filter the original Sandbox owner and actual lifecycle status before deriving its required services. | rules::connection_target_record_visible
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
                rules::connection_target_record_visible(
                    ConnectionTargetRecord::Sandbox(sandbox.status as u8),
                    sandbox.owner.as_str(),
                    caller.subject.as_str(),
                )
            })
            .ok_or(ConnectionError::NotFound)?;
        Ok(sandbox
            .profile
            .content
            .connection_services_for_grants(&sandbox.credential.effective_reaches()))
    }

    // formal: core — Project the successful policy read to the profile calculation and preserve the unavailable response on failure. | rules::connection_policy_read
    async fn profile_services(
        &self,
        content: &layer2_core::profiles::SandboxProfileContent,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        let policy = rules::connection_policy_read(self.policy.current_sandbox_policy().await)
            .ok_or(ConnectionError::Unavailable)?;
        Ok(content.connection_services_for_grants(
            &content.credential_services(&policy.baseline_services),
        ))
    }
}

#[async_trait::async_trait]
impl ConnectionTargets for StoredConnectionTargets {
    // formal: core — Route the original Agent service scope to its owner check, or use the ordinary service lookup. | rules::repository_target_route
    async fn repository_target(
        &self,
        caller: &Caller,
        target: &ConnectionTarget,
    ) -> Result<RepositoryTarget, ConnectionError> {
        let scope = match target {
            ConnectionTarget::AgentServiceAccess { id, services } => Some((id, services)),
            _ => None,
        };
        match rules::repository_target_route(scope) {
            RepositoryTargetRoute::ResolveScope((id, services)) => {
                scope::resolve(
                    self.sandbox_model.as_ref(),
                    self.policy.as_ref(),
                    caller,
                    id,
                    services,
                )
                .await
            }
            RepositoryTargetRoute::ResolveServices => Ok(RepositoryTarget {
                services: self.services(caller, target).await?,
                ..Default::default()
            }),
        }
    }

    // formal: core — Choose the capability from the actual target kind and keep each original lookup subject to its visibility check. | rules::connection_target_capability
    async fn services(
        &self,
        caller: &Caller,
        target: &ConnectionTarget,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        let kind = match target {
            ConnectionTarget::SandboxProfile { .. } => ConnectionTargetKind::Profile,
            ConnectionTarget::AgentAccessRequest { .. } => ConnectionTargetKind::AccessRequest,
            ConnectionTarget::AgentServiceAccess { .. } => ConnectionTargetKind::AgentServiceAccess,
            ConnectionTarget::Sandbox { .. } => ConnectionTargetKind::Sandbox,
            ConnectionTarget::Workspace { .. } => ConnectionTargetKind::Workspace,
            ConnectionTarget::Agent { .. } => ConnectionTargetKind::Agent,
            ConnectionTarget::Launch { .. } => ConnectionTargetKind::Launch,
        };
        require_capability(caller, rules::connection_target_capability(kind))?;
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
                        rules::connection_target_record_visible(
                            ConnectionTargetRecord::Profile {
                                retired: profile.retired_at.is_some(),
                                visibility: profile.visibility as u8,
                            },
                            profile.owner.as_str(),
                            caller.subject.as_str(),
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
                        rules::connection_target_record_visible(
                            ConnectionTargetRecord::Workspace {
                                removed: workspace.removed_at.is_some(),
                            },
                            workspace.owner.as_str(),
                            caller.subject.as_str(),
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
                        rules::connection_target_record_visible(
                            ConnectionTargetRecord::Agent(agent.status as u8),
                            agent.owner.as_str(),
                            caller.subject.as_str(),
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

// formal: core — Apply the checked target policy to the actual Authorization capability observations. | rules::target_capability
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

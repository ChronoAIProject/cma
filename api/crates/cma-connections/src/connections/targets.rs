use std::sync::Arc;

use cma_types::ids::TriggerId;
use cma_types::LaunchId;

pub use layer1_public::rest::repository_connection_facts::ConnectionTarget;
use layer1_public::rest::repository_connection_facts::GitHubBindingFacts;
use layer2_core::{
    profiles::ProfileVisibility,
    sandbox::{AgentStatus, SandboxStatus},
    Caller, Capability, SandboxId, ServiceId,
};

use layer2_core::SubjectId;

use super::browser::ConnectionError;
use super::target_baseline;
use super::target_resources::{
    agent_services, sandbox_services, workspace_services, ConnectionResourceLookup,
};
use super::{
    ConnectionAccessRequestLookup, ConnectionBaselineLookup, ConnectionProfileLookup,
    ConnectionProvenanceLookup, ConnectionServiceProfile,
};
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

/// The binding and immutable Trigger revision from an owner-scoped Launch.
pub struct ConnectionLaunchFacts {
    pub sandbox: Option<SandboxId>,
    pub trigger: TriggerId,
    pub revision: String,
}

#[async_trait::async_trait]
pub trait ConnectionLaunchLookup: Send + Sync {
    async fn launch(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
    ) -> Result<Option<ConnectionLaunchFacts>, ConnectionError>;

    /// Read the Sandbox profile from the exact published Trigger revision.
    async fn revision_profile(
        &self,
        trigger: &TriggerId,
        revision: &str,
    ) -> Result<Option<Box<dyn ConnectionServiceProfile>>, ConnectionError>;
}

pub struct StoredConnectionTargets {
    pub provenance: Arc<dyn ConnectionProvenanceLookup>,
    pub access_requests: Arc<dyn ConnectionAccessRequestLookup>,
    pub resources: Arc<dyn ConnectionResourceLookup>,
    pub sandbox_profiles: Arc<dyn ConnectionProfileLookup>,
    pub launches: Arc<dyn ConnectionLaunchLookup>,
    pub baseline: Arc<dyn ConnectionBaselineLookup>,
}

impl StoredConnectionTargets {
    // formal: core — Project the successful policy read to the profile calculation and preserve the unavailable response on failure. | target_baseline::read
    async fn profile_services(
        &self,
        profile: &dyn ConnectionServiceProfile,
    ) -> Result<Vec<ServiceId>, ConnectionError> {
        let baseline = target_baseline::read(self.baseline.as_ref()).await?;
        Ok(profile.services_for_baseline(&baseline))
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
                resolve_repository_scope(
                    self.provenance.as_ref(),
                    self.baseline.as_ref(),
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
            ConnectionTarget::AgentServiceAccess { id, services } => resolve_repository_scope(
                self.provenance.as_ref(),
                self.baseline.as_ref(),
                caller,
                id,
                services,
            )
            .await
            .map(|target| target.services),
            ConnectionTarget::AgentAccessRequest { id } => rules::access_request_read(
                self.access_requests
                    .access_request_services(&caller.subject, id)
                    .await,
            ),
            ConnectionTarget::SandboxProfile { profile } => {
                let visible = self
                    .sandbox_profiles
                    .profile(&profile.id)
                    .await?
                    .filter(|profile| {
                        rules::connection_target_record_visible(
                            ConnectionTargetRecord::Profile {
                                retired: profile.retired,
                                visibility: profile.visibility as u8,
                            },
                            profile.owner.as_str(),
                            caller.subject.as_str(),
                        )
                    })
                    .ok_or(ConnectionError::NotFound)?;
                let revision = self
                    .sandbox_profiles
                    .revision(&visible.id, profile.revision)
                    .await?
                    .ok_or(ConnectionError::NotFound)?;
                self.profile_services(revision.as_ref()).await
            }
            ConnectionTarget::Sandbox { id } => {
                sandbox_services(self.resources.as_ref(), caller, id).await
            }
            ConnectionTarget::Workspace { id } => {
                workspace_services(self.resources.as_ref(), caller, id).await
            }
            ConnectionTarget::Agent { id } => {
                agent_services(self.resources.as_ref(), caller, id).await
            }
            ConnectionTarget::Launch { id } => {
                let launch = self
                    .launches
                    .launch(id, &caller.subject)
                    .await?
                    .ok_or(ConnectionError::NotFound)?;
                let (trigger, revision) = match rules::launch_grant_source(
                    launch.sandbox,
                    launch.trigger,
                    launch.revision,
                ) {
                    LaunchGrantSource::Sandbox(sandbox) => {
                        return sandbox_services(self.resources.as_ref(), caller, &sandbox).await
                    }
                    LaunchGrantSource::Profile { trigger, revision } => (trigger, revision),
                };
                let profile = self
                    .launches
                    .revision_profile(&trigger, &revision)
                    .await?
                    .ok_or(ConnectionError::NotFound)?;
                self.profile_services(profile.as_ref()).await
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

#[doc = "Read the owner-bound requirements for an explicit Agent service scope."]
pub use scope::resolve as resolve_repository_scope;

#[cfg(test)]
#[path = "targets_access_tests.rs"]
mod access_tests;

#[cfg(test)]
#[path = "targets_launch_tests.rs"]
mod launch_tests;

#[cfg(test)]
#[path = "targets_profile_tests.rs"]
mod profile_tests;

use std::{collections::BTreeSet, sync::Arc};

use layer2_core::{
    sandbox::{SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError},
    trigger_domain::ServiceConnectionBroker,
    ServiceId, SubjectId,
};

pub struct ConnectionPrerequisite {
    identity: Arc<dyn SandboxCredentialPrerequisite>,
    connections: Arc<dyn ServiceConnectionBroker>,
    policy: Arc<dyn layer2_core::sandbox::SandboxPolicySource>,
    exact_github: Option<Arc<dyn crate::github::RepositoryAccess>>,
}

impl ConnectionPrerequisite {
    pub fn with_exact_github(
        mut self: Arc<Self>,
        broker: Arc<dyn crate::github::RepositoryAccess>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("connection prerequisite is configured before sharing")
            .exact_github = Some(broker);
        self
    }

    pub fn new(
        identity: Arc<dyn SandboxCredentialPrerequisite>,
        connections: Arc<dyn ServiceConnectionBroker>,
        policy: Arc<dyn layer2_core::sandbox::SandboxPolicySource>,
    ) -> Arc<Self> {
        Arc::new(Self {
            identity,
            connections,
            policy,
            exact_github: None,
        })
    }
}

#[async_trait::async_trait]
impl SandboxCredentialPrerequisite for ConnectionPrerequisite {
    async fn check_sandbox(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        if !sandbox.credential.source.is_managed() {
            return if crate::rules::unmanaged_prerequisite(
                sandbox.credential.validate(),
                sandbox.credential.current.is_some(),
            ) {
                Ok(())
            } else {
                Err(SandboxCredentialPrerequisiteError::SetupRequired)
            };
        }
        let reaches = sandbox.credential.effective_reaches();
        let mut services = sandbox
            .profile
            .content
            .connection_services_for_grants(&reaches);
        if let Some(initial) = sandbox.credential.selected_repository_connection() {
            use crate::{github::GitHubRepositoryNeed, rules::RepositoryScopeRefusal};
            use layer2_core::sandbox::RepositoryCredentialRequirement;
            let broker = self.exact_github.as_ref().ok_or_else(unavailable)?;
            let need = match initial.requirement {
                RepositoryCredentialRequirement::PublicRepositoryWrite => {
                    GitHubRepositoryNeed::PublicRepositoryWrite
                }
                RepositoryCredentialRequirement::PrivateRepositoryRead => {
                    GitHubRepositoryNeed::PrivateRepositoryRead
                }
            };
            let status = broker
                .exact_github_scope_check(&sandbox.owner, &initial.selection.connection_id, need)
                .await
                .status();
            crate::rules::repository_scope_prerequisite(status, &initial.selection.service)
                .map_err(|reason| match reason {
                    RepositoryScopeRefusal::NeedsConnection(service) => {
                        SandboxCredentialPrerequisiteError::ConnectionsRequired {
                            services: vec![service.clone()],
                        }
                    }
                    RepositoryScopeRefusal::Unavailable => unavailable(),
                })?;
            let ids = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
            let mut keep =
                crate::rules::scope_service_retention(&ids, initial.selection.service.as_str())
                    .into_iter();
            services.retain(|_| keep.next().expect("one scope decision per service"));
        }
        self.check_services(&sandbox.owner, &services).await
    }

    async fn connection_services(
        &self,
        profile: &layer2_core::profiles::SandboxProfileContent,
    ) -> Result<Vec<ServiceId>, SandboxCredentialPrerequisiteError> {
        let policy = self
            .policy
            .current_sandbox_policy()
            .await
            .map_err(|_| unavailable())?;
        Ok(profile.connection_services_for_grants(
            &profile.credential_services(&policy.baseline_services),
        ))
    }

    async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.identity.check(owner).await
    }

    async fn check_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.check(owner).await.inspect_err(|error| {
            let error_kind = match error {
                SandboxCredentialPrerequisiteError::SetupRequired => "credential_setup_required",
                SandboxCredentialPrerequisiteError::ConnectionsRequired { .. } => {
                    "connections_required"
                }
                SandboxCredentialPrerequisiteError::Unavailable(_) => "identity_unavailable",
            };
            tracing::warn!(boundary = "owner_credentials", error_kind,
                owner_id = %owner.as_str().chars().take(128).collect::<String>(),
                "Sandbox owner credential prerequisite failed");
        })?;
        let requirements = self
            .connections
            .requirements(owner, services)
            .await
            .map_err(|_| {
                tracing::warn!(boundary = "service_connections", error_kind = "connection_lookup_unavailable",
                    owner_id = %owner.as_str().chars().take(128).collect::<String>(),
                    "Sandbox connection prerequisite failed");
                unavailable()
            })?;
        let expected = services.iter().collect::<BTreeSet<_>>();
        let actual = requirements
            .iter()
            .map(|requirement| &requirement.service)
            .collect::<BTreeSet<_>>();
        if !crate::rules::prerequisite_rows_match(
            expected.len(),
            requirements.len(),
            expected == actual,
        ) {
            tracing::warn!(boundary = "service_connections", error_kind = "connection_set_mismatch",
                owner_id = %owner.as_str().chars().take(128).collect::<String>(),
                "Sandbox connection prerequisite failed");
            return Err(unavailable());
        }
        let observed = requirements
            .iter()
            .map(|row| (&row.service, row.needs_connection()))
            .collect::<Vec<_>>();
        let missing = crate::rules::missing_prerequisites(&observed);
        if missing.is_empty() {
            Ok(())
        } else {
            Err(SandboxCredentialPrerequisiteError::ConnectionsRequired {
                services: missing.into_iter().cloned().collect(),
            })
        }
    }
}

fn unavailable() -> SandboxCredentialPrerequisiteError {
    SandboxCredentialPrerequisiteError::Unavailable(
        "required connections could not be verified".into(),
    )
}

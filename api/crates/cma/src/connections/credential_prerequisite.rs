use std::sync::Arc;

use cma_connections::{
    ConnectionIdentityPrerequisite, ConnectionPrerequisite, SandboxPrerequisiteFacts,
    SelectedRepositoryRequirement,
};
use layer2_core::{
    profiles::SandboxProfileContent,
    sandbox::{
        Sandbox, SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError,
        SandboxPolicySource,
    },
    ServiceId, SubjectId,
};

struct SandboxIdentity(Arc<dyn SandboxCredentialPrerequisite>);

#[async_trait::async_trait]
impl ConnectionIdentityPrerequisite for SandboxIdentity {
    // formal: no decision — Forward the exact owner and identity result.
    async fn check_identity(
        &self,
        owner: &SubjectId,
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.0.check(owner).await
    }
}

// formal: no decision — Adapt the supplied identity authority to the Connections port.
pub(crate) fn connection_identity(
    identity: Arc<dyn SandboxCredentialPrerequisite>,
) -> Arc<dyn ConnectionIdentityPrerequisite> {
    Arc::new(SandboxIdentity(identity))
}

struct CredentialPrerequisite {
    connections: Arc<ConnectionPrerequisite>,
    policy: Arc<dyn SandboxPolicySource>,
}

#[async_trait::async_trait]
impl SandboxCredentialPrerequisite for CredentialPrerequisite {
    // formal: no decision — Forward the owner to the existing identity authority.
    async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.connections.check(owner).await
    }

    // formal: blocked — The Layer 2 Sandbox credential model supplies source, validation and selected-repository facts to the checked Connections prerequisite. | prerequisite_checks_the_selected_scope_before_identity_or_generic_services
    async fn check_sandbox(
        &self,
        sandbox: &Sandbox,
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        let credential = &sandbox.credential;
        let facts = if credential.source.is_managed() {
            let reaches = credential.effective_reaches();
            let services = sandbox
                .profile
                .content
                .connection_services_for_grants(&reaches);
            let repository = credential.selected_repository_connection().map(|initial| {
                SelectedRepositoryRequirement {
                    service: &initial.selection.service,
                    connection_id: &initial.selection.connection_id,
                    operation: initial.requirement,
                }
            });
            SandboxPrerequisiteFacts::Managed {
                services,
                repository,
            }
        } else {
            SandboxPrerequisiteFacts::Unmanaged {
                credential_valid: credential.validate(),
                has_current_credential: credential.current.is_some(),
            }
        };
        self.connections.check_sandbox(&sandbox.owner, facts).await
    }

    // formal: blocked — Async Layer 2 SandboxPolicySource supplies the baseline. The profile model applies its existing service projection.
    async fn connection_services(
        &self,
        profile: &SandboxProfileContent,
    ) -> Result<Vec<ServiceId>, SandboxCredentialPrerequisiteError> {
        let policy = self.policy.current_sandbox_policy().await.map_err(|_| {
            SandboxCredentialPrerequisiteError::Unavailable(
                "required connections could not be verified".into(),
            )
        })?;
        Ok(profile.connection_services_for_grants(
            &profile.credential_services(&policy.baseline_services),
        ))
    }

    // formal: no decision — Forward the owner and exact service list to Connections.
    async fn check_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.connections.check_services(owner, services).await
    }
}

// formal: no decision — Carry the connection service and Sandbox policy into the application adapter.
pub(crate) fn credential_prerequisite(
    connections: Arc<ConnectionPrerequisite>,
    policy: Arc<dyn SandboxPolicySource>,
) -> Arc<dyn SandboxCredentialPrerequisite> {
    Arc::new(CredentialPrerequisite {
        connections,
        policy,
    })
}

use std::sync::Arc;

use cma_connections::{
    github::GitHubRepositoryNeed, ConnectionPrerequisite, InitialRepositoryRequirement,
    SandboxPrerequisiteFacts,
};
use layer2_core::{
    profiles::SandboxProfileContent,
    sandbox::{
        RepositoryCredentialRequirement, Sandbox, SandboxCredentialPrerequisite,
        SandboxCredentialPrerequisiteError, SandboxPolicySource,
    },
    ServiceId, SubjectId,
};

struct CredentialPrerequisite {
    connections: Arc<ConnectionPrerequisite>,
    policy: Arc<dyn SandboxPolicySource>,
}

#[async_trait::async_trait]
impl SandboxCredentialPrerequisite for CredentialPrerequisite {
    // formal: no decision — Forward the original owner to the Connections identity check.
    async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.connections.check(owner).await
    }

    // formal: blocked — The Layer 2 credential model supplies the original source, grants and both repository observations. Connections checks the exact selection with optional_initial_repository_selection. | prerequisite_checks_the_selected_scope_before_identity_or_generic_services
    async fn check_sandbox(
        &self,
        sandbox: &Sandbox,
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        let credential = &sandbox.credential;
        let facts = if credential.source.is_managed() {
            let services = sandbox
                .profile
                .content
                .connection_services_for_grants(&credential.effective_reaches());
            let initial = credential.source.initial_connection().map(|requirement| {
                InitialRepositoryRequirement {
                    service: &requirement.selection.service,
                    connection_id: &requirement.selection.connection_id,
                    operation: match requirement.requirement {
                        RepositoryCredentialRequirement::PublicRepositoryWrite => {
                            GitHubRepositoryNeed::PublicRepositoryWrite
                        }
                        RepositoryCredentialRequirement::PrivateRepositoryRead => {
                            GitHubRepositoryNeed::PrivateRepositoryRead
                        }
                    },
                }
            });
            let selected = credential
                .selected_connection()
                .map(|selection| (&selection.service, selection.connection_id.as_str()));
            SandboxPrerequisiteFacts::Managed {
                services,
                initial,
                selected,
            }
        } else {
            SandboxPrerequisiteFacts::Unmanaged {
                credential_valid: credential.validate(),
                has_current_credential: credential.current.is_some(),
            }
        };
        self.connections.check_sandbox(&sandbox.owner, facts).await
    }

    // formal: blocked — Async SandboxPolicySource and the profile model supply the baseline and complete service projection. Connections policy_result preserves the load outcome. | prerequisite_reports_only_missing_services_in_provider_order
    async fn connection_services(
        &self,
        profile: &SandboxProfileContent,
    ) -> Result<Vec<ServiceId>, SandboxCredentialPrerequisiteError> {
        let policy =
            ConnectionPrerequisite::policy_result(self.policy.current_sandbox_policy().await)?;
        Ok(profile.connection_services_for_grants(
            &profile.credential_services(&policy.baseline_services),
        ))
    }

    // formal: no decision — Forward the original owner and exact service list.
    async fn check_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        self.connections.check_services(owner, services).await
    }
}

// formal: no decision — Carry the existing connection and policy ports into the application adapter.
pub(crate) fn credential_prerequisite(
    connections: Arc<ConnectionPrerequisite>,
    policy: Arc<dyn SandboxPolicySource>,
) -> Arc<dyn SandboxCredentialPrerequisite> {
    Arc::new(CredentialPrerequisite {
        connections,
        policy,
    })
}

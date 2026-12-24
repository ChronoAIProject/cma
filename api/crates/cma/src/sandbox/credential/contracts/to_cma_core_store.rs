//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, Clone)]
pub(crate) struct CredentialMaterial {
    pub source: layer2_core::sandbox::SandboxCredentialSource,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub authority: SandboxCredentialAuthority,
    pub value: SecretValue,
    pub github_route: Option<layer3_adapter::GithubCredentialRoute>,
}

impl CredentialMaterial {
    pub(crate) fn matches_connection(&self, sandbox: &Sandbox) -> bool {
        let expected = sandbox.credential.selected_connection();
        match (expected, &self.github_route) {
            (None, None) => true,
            (Some(selection), Some(route)) => {
                selection.service.as_str() == crate::trigger::GITHUB_SERVICE
                    && selection.connection_id == route.service_id
                    && route.is_valid()
                    && match (
                        sandbox.credential.selected_repository_connection(),
                        &route.repository_scope,
                    ) {
                        (None, None) => true,
                        (Some(initial), Some(scope)) => {
                            use layer2_core::sandbox::RepositoryCredentialRequirement as Need;
                            scope.repository == initial.repository
                                && matches!(
                                    (initial.requirement, scope.required_scope),
                                    (
                                        Need::PublicRepositoryWrite,
                                        layer3_adapter::GithubRepositoryScopeNeed::PublicRepo
                                    ) | (
                                        Need::PrivateRepositoryRead,
                                        layer3_adapter::GithubRepositoryScopeNeed::Repo
                                    )
                                )
                        }
                        _ => false,
                    }
            }
            _ => false,
        }
    }

    pub(crate) fn matches_source(&self) -> bool {
        use layer2_core::sandbox::SandboxCredentialSource;
        use sha2::{Digest, Sha256};
        self.source.accepts(&self.authority)
            && self
                .github_route
                .as_ref()
                .is_none_or(|route| self.source.is_managed() && route.is_valid())
            && match &self.source {
                SandboxCredentialSource::Managed
                | SandboxCredentialSource::ManagedConnection { .. } => true,
                SandboxCredentialSource::Binding { .. } => {
                    format!(
                        "provided-{:x}",
                        Sha256::digest(self.value.expose().as_bytes())
                    ) == self.authority.provider_key_id
                }
                SandboxCredentialSource::Provided { key_sha256 } => {
                    &format!("{:x}", Sha256::digest(self.value.expose().as_bytes())) == key_sha256
                }
            }
    }
}

/// Non-secret outbox entry for a provider key which lost a custody race.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CredentialRevocation {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub provider_key_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CredentialCustodyError {
    #[error("credential generation already exists")]
    Duplicate,
    #[error("credential custody unavailable: {0}")]
    Unavailable(String),
    #[error("stored credential custody is not usable: {0}")]
    Corrupt(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CredentialError {
    #[error("verified owner reauthorization is required")]
    OwnerReauthorization {
        previous: layer2_core::sandbox::RetirementAuthorityVersion,
        missing: bool,
    },
    #[error("verified owner authorization changed before retirement revocation")]
    RetirementAuthorityReplaced(RetirementAuthorityVersion),
    #[error("credential issuance is uncertain; retry reconciliation")]
    Uncertain,
    #[error("service is not granted: {0}")]
    ServiceNotGranted(ServiceId),
    #[error("credential dependency unavailable: {0}")]
    Unavailable(String),
    #[error("credential authority was refused: {0}")]
    Security(String),
}

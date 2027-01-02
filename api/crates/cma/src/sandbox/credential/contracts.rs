use crate::auth::{persistence::SecretValue, AuthState};
use layer2_core::{
    sandbox::{RetirementAuthorityVersion, Sandbox, SandboxCredentialAuthority},
    SandboxId, ServiceId, SubjectId,
};
use std::time::SystemTime;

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
    // formal: blocked — Execute the exact connection and repository checks requested by Ops. | cross-crate call | credential_connection selects revised versus initial authority and exact route and repository identity; Wire validates the same route. | sandbox::credential::issuance::fingerprint::tests::connection_qualification_uses_the_exact_retained_route
    pub(crate) fn matches_connection(&self, sandbox: &Sandbox) -> bool {
        use cma_sandbox_ops::credential_checks::{
            credential_connection, ConnectionAction, ConnectionInputs, InitialConnection,
        };
        use layer2_core::sandbox::RepositoryCredentialRequirement as Need;
        use layer3_adapter::GithubRepositoryScopeNeed as ScopeNeed;

        let credential = &sandbox.credential;
        let route = self.github_route.as_ref();
        let input = ConnectionInputs {
            github: crate::trigger::GITHUB_SERVICE,
            revised: credential.service_scope.as_ref().map(|scope| {
                scope
                    .connection
                    .as_ref()
                    .map(|selection| (selection.service.as_str(), selection.connection_id.as_str()))
            }),
            initial: credential
                .source
                .initial_connection()
                .map(|initial| InitialConnection {
                    service: initial.selection.service.as_str(),
                    id: &initial.selection.connection_id,
                    repository: &initial.repository,
                    public_write: matches!(initial.requirement, Need::PublicRepositoryWrite),
                }),
            route_id: route.map(|route| route.service_id.as_str()),
        };
        let mut valid_route = None;
        let mut repository = None;
        loop {
            match credential_connection(input, valid_route, repository) {
                ConnectionAction::Refuse => return false,
                ConnectionAction::ValidateRoute => {
                    valid_route = route.map(|route| route.is_valid());
                }
                ConnectionAction::ReadRepository => {
                    repository = Some(route.and_then(|route| route.repository_scope.as_ref()).map(
                        |scope| {
                            (
                                scope.repository.as_str(),
                                matches!(scope.required_scope, ScopeNeed::PublicRepo),
                            )
                        },
                    ));
                }
                ConnectionAction::Accept => return true,
            }
        }
    }

    // formal: blocked — Execute the binding syntax, route and digest reads requested by Ops. | cross-crate and digest libraries | credential_source decides which observations are needed, stored authority, and exact supplied digest agreement. | sandbox::credential::issuance::fingerprint::tests::supplied_material_requires_the_exact_digest_and_source_authority
    pub(crate) fn matches_source(&self) -> bool {
        use cma_sandbox_ops::credential_checks::{
            credential_source, BindingShape, SourceAction, SourceAuthority, SourceObservations,
        };
        use sha2::{Digest, Sha256};
        let source = super::material_source(&self.source);
        let authority = SourceAuthority {
            provider_id: &self.authority.provider_key_id,
            version: self.authority.provider_state_version,
            expiry: &self.authority.expires_at,
        };
        let route = self.github_route.as_ref();
        let mut binding = None;
        let mut valid_route = None;
        let mut digest: Option<String> = None;
        loop {
            match credential_source(
                source,
                authority,
                route.is_some(),
                SourceObservations {
                    binding,
                    valid_route,
                    digest: digest.as_deref(),
                },
            ) {
                SourceAction::Refuse => return false,
                SourceAction::ReadBinding { id, tool_endpoint } => {
                    let valid_id = layer2_core::sandbox::binding::valid_id(id, 1);
                    binding = Some(BindingShape {
                        valid_id,
                        endpoint: tool_endpoint.filter(|_| valid_id).map(|endpoint| {
                            (
                                endpoint.len(),
                                endpoint.chars().any(char::is_whitespace),
                                endpoint.chars().any(char::is_control),
                            )
                        }),
                    });
                }
                SourceAction::ValidateRoute => valid_route = route.map(|route| route.is_valid()),
                SourceAction::DigestValue => {
                    digest = Some(format!(
                        "{:x}",
                        Sha256::digest(self.value.expose().as_bytes())
                    ));
                }
                SourceAction::Accept => return true,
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

#[async_trait::async_trait]
pub(crate) trait SandboxCredentialCustody: Send + Sync {
    #[cfg(test)]
    async fn requires_no_resend(&self, _sandbox: &Sandbox) -> Result<bool, CredentialCustodyError> {
        Ok(false)
    }

    async fn issuance(
        &self,
        _sandbox: &Sandbox,
    ) -> Result<Option<super::CredentialIssuance>, CredentialCustodyError> {
        Err(CredentialCustodyError::Unavailable(
            "issuance custody is not supported".into(),
        ))
    }
    #[cfg(test)]
    async fn begin_issuance(
        &self,
        _sandbox: &Sandbox,
        _intent: &super::CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        Err(CredentialCustodyError::Unavailable(
            "issuance custody is not supported".into(),
        ))
    }
    #[cfg(test)]
    async fn accept_issuance(
        &self,
        _sandbox: &Sandbox,
        _intent: &super::CredentialIssuance,
        _material: &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError> {
        Err(CredentialCustodyError::Unavailable(
            "issuance custody is not supported".into(),
        ))
    }
    #[cfg(test)]
    async fn observe_issuance(
        &self,
        _sandbox: &Sandbox,
        _intent: &super::CredentialIssuance,
        _observation: super::IssuanceObservation,
        _now: SystemTime,
    ) -> Result<(), CredentialCustodyError> {
        Err(CredentialCustodyError::Unavailable(
            "issuance custody is not supported".into(),
        ))
    }

    /// Retain supplied material only. Managed material requires an issuance intent
    /// and current work authority through `accept_issuance`.
    async fn insert(&self, material: CredentialMaterial) -> Result<(), CredentialCustodyError>;
    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError>;
    async fn list(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialMaterial>, CredentialCustodyError>;
    #[cfg(test)]
    async fn delete(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<(), CredentialCustodyError>;
    #[cfg(test)]
    async fn queue_revocation(
        &self,
        revocation: CredentialRevocation,
    ) -> Result<(), CredentialCustodyError>;
    async fn revocations(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialRevocation>, CredentialCustodyError>;
    #[cfg(test)]
    async fn delete_revocation(
        &self,
        sandbox_id: &SandboxId,
        provider_key_id: &str,
    ) -> Result<(), CredentialCustodyError>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CredentialError {
    #[error("Sandbox service access needs owner approval")]
    RenewalApprovalRequired,
    #[error("Sandbox service renewal authority could not be verified")]
    RenewalAuthorityUnavailable,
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

#[derive(Clone, Copy)]
pub(crate) struct RetirementAuthorityObservation {
    pub version: RetirementAuthorityVersion,
    pub consent_scope: [u8; 32],
}

#[derive(Clone, Copy)]
pub(crate) struct ExpiredApiApproval {
    pub(crate) approved_ms: i64,
    pub(crate) consent_id: Option<Option<[u8; 16]>>,
}

pub(crate) struct MaintenanceOwnerToken {
    pub(crate) value: SecretValue,
    pub(crate) expired_api_approval: Option<ExpiredApiApproval>,
}

#[async_trait::async_trait]
pub(crate) trait OwnerTokenSource: Send + Sync {
    async fn retirement_baseline(
        &self,
        _sandbox: &Sandbox,
    ) -> Result<Option<layer2_core::sandbox::RetirementAuthorityVersion>, CredentialError> {
        Ok(None)
    }
    async fn retirement_token(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.token_for_sandbox(sandbox).await
    }
    async fn retirement_authority_version(
        &self,
        _sandbox: &Sandbox,
        _token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        Ok(None)
    }
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String>;
    async fn maintenance_owner_token(
        &self,
        sandbox: &Sandbox,
        _clock: &(dyn Fn() -> SystemTime + Sync),
    ) -> Result<MaintenanceOwnerToken, CredentialError> {
        Ok(MaintenanceOwnerToken {
            value: self
                .token_for_sandbox(sandbox)
                .await
                .map_err(CredentialError::Unavailable)?
                .ok_or(CredentialError::RenewalApprovalRequired)?,
            expired_api_approval: None,
        })
    }

    async fn require_renewal_scope(
        &self,
        _sandbox: &Sandbox,
        _token: &SecretValue,
        _approval: ExpiredApiApproval,
        _required: &std::collections::BTreeSet<layer2_core::ServiceId>,
    ) -> Result<(), CredentialError> {
        Err(CredentialError::RenewalApprovalRequired)
    }

    async fn token_for_sandbox(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.token_for(&sandbox.owner).await
    }
}

#[async_trait::async_trait]
impl OwnerTokenSource for AuthState {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        self.delegated_credential_for(owner)
            .await
            .map_err(|error| error.to_string())
    }
}

#[async_trait::async_trait]
pub(crate) trait SandboxCredentialController: Send + Sync {
    fn uses_retirement_reauthorization(&self, _sandbox: &Sandbox) -> bool {
        false
    }

    /// Check authority before any phase that will restore runtime access.
    /// Ordinary credentials retain their existing lifecycle authorization.
    async fn require_lifecycle_restore(&self, _sandbox: &Sandbox) -> Result<(), CredentialError> {
        Ok(())
    }
    #[cfg(test)]
    async fn issue(
        &self,
        sandbox: &Sandbox,
        generation: u64,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError>;
    async fn material(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError>;
    #[cfg(test)]
    async fn custodied(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialMaterial>, CredentialError>;
    #[cfg(test)]
    async fn forget(&self, sandbox_id: &SandboxId, generation: u64) -> Result<(), CredentialError>;
    #[cfg(test)]
    async fn forget_provider(
        &self,
        sandbox_id: &SandboxId,
        provider_key_id: &str,
    ) -> Result<(), CredentialError> {
        for material in self.custodied(sandbox_id).await? {
            if material.authority.provider_key_id == provider_key_id {
                self.forget(sandbox_id, material.authority.generation)
                    .await?;
            }
        }
        Ok(())
    }
    async fn revoke(&self, sandbox: &Sandbox, provider_key_id: &str)
        -> Result<(), CredentialError>;
    #[cfg(test)]
    async fn settle_revocations(&self, _sandbox: &Sandbox) -> Result<(), CredentialError> {
        Ok(())
    }
}

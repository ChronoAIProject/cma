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
    // formal: blocked — Compare retained route material with the selected connection and repository requirement. | cross-crate call | cma-auth proves consent_targets::key_scope. CMA compares its selected pair and retained repository with the stored route. | store::sandbox_mongo_integration_tests::released_runtime_revival_tests::revive_successor_tests::cleared_connection_uses_only_revised_services_for_consent_and_mint
    pub(crate) fn matches_connection(&self, sandbox: &Sandbox) -> bool {
        let scope = super::owner_tokens::credential_key_scope(sandbox);
        let expected = scope.connection.as_ref();
        match (expected, &self.github_route) {
            (None, None) => true,
            (Some(selection), Some(route)) => {
                selection.service.as_str() == crate::trigger::GITHUB_SERVICE
                    && selection.connection_id == route.service_id
                    && route.is_valid()
                    && match (scope.repository, &route.repository_scope) {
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

    // formal: blocked — Observe authority, then only the requested route or digest comparison. | cross-crate call | cma-auth proves retirement_custody::material_matches and cma-runtime-wire proves runtime::route::credential_route_valid. CMA passes the source kind and Boolean observations. | sandbox::credential::tests::legacy_admission_tests::material_checks_use_the_route_or_the_source_specific_digest
    pub(crate) fn matches_source(&self) -> bool {
        use cma_auth::retirement_custody::{material_matches, MaterialKind, SourceCheck};
        use layer2_core::sandbox::SandboxCredentialSource as Source;
        use sha2::{Digest, Sha256};

        let accepts = self.source.accepts(&self.authority);
        let kind = match &self.source {
            Source::Managed => MaterialKind::Managed,
            Source::ManagedConnection { .. } => MaterialKind::ManagedConnection,
            Source::Binding { .. } => MaterialKind::Binding,
            Source::Provided { .. } => MaterialKind::Provided,
        };
        let route = self.github_route.as_ref();
        let mut valid_route = None;
        let mut digest_matches = None;
        loop {
            match material_matches(kind, accepts, route.is_some(), valid_route, digest_matches) {
                SourceCheck::Accept => return true,
                SourceCheck::Reject => return false,
                SourceCheck::CheckRoute => {
                    valid_route = Some(route.is_some_and(|route| route.is_valid()));
                }
                SourceCheck::CompareProviderId => {
                    let digest = Sha256::digest(self.value.expose().as_bytes());
                    digest_matches =
                        Some(format!("provided-{digest:x}") == self.authority.provider_key_id);
                }
                SourceCheck::CompareSuppliedDigest => {
                    let digest = Sha256::digest(self.value.expose().as_bytes());
                    digest_matches = Some(matches!(&self.source, Source::Provided { key_sha256 }
                        if &format!("{digest:x}") == key_sha256));
                }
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
    #[error("waiting for personal access")]
    WaitingForAccess,
    #[error("replacement key needs additional service consent")]
    MissingConsent {
        services: Vec<String>,
        consent_url: Option<String>,
    },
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
    async fn preparation_authority(
        &self,
        sandbox: &Sandbox,
    ) -> Result<(Option<SecretValue>, Option<&AuthState>), String> {
        Ok((self.token_for_sandbox(sandbox).await?, None))
    }
    async fn retirement_access(
        &self,
        _owner: &SubjectId,
    ) -> Option<cma_auth::person_access::StoredAccess> {
        None
    }

    async fn return_access_for_erasure(
        &self,
        _deletion: &layer2_core::account_deletion::AccountDeletion,
    ) -> Result<(), String> {
        Err("access return unavailable".into())
    }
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
    async fn preparation_authority(
        &self,
        sandbox: &Sandbox,
    ) -> Result<(Option<SecretValue>, Option<&AuthState>), String> {
        Ok((self.token_for(&sandbox.owner).await?, Some(self)))
    }
    async fn retirement_access(
        &self,
        owner: &SubjectId,
    ) -> Option<cma_auth::person_access::StoredAccess> {
        AuthState::retirement_access(self, owner).await
    }

    async fn return_access_for_erasure(
        &self,
        deletion: &layer2_core::account_deletion::AccountDeletion,
    ) -> Result<(), String> {
        AuthState::return_access_for_erasure(self, deletion)
            .await
            .map_err(|_| "cannot prepare access return".to_owned())
    }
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

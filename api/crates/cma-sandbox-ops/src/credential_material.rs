//! Non-secret authority evidence and redacted material shared by Sandbox credential operations.
use crate::credential_material_rules::{
    self, CredentialAuthorityIdentity, CredentialDigestCheck, CredentialRouteCheck,
    CredentialSourceIdentity, ImageCredentialIdentity, IssuanceResume, IssuanceResumeIdentity,
    MaterialOwner, MintMaterialIdentity, MintRepositoryIdentity, MintRouteIdentity,
    RetirementRenewal, RetirementVerdict, RetirementVersion,
};
use cma_auth::SecretValue;
use layer2_core::{
    sandbox::{
        RepositoryCredentialRequirement, RetirementAuthorityVersion, RetirementCredentialRecovery,
        Sandbox, SandboxCredentialAuthority, SandboxCredentialSource,
    },
    SandboxId, ServiceId, SubjectId,
};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Durable identity of a credential issuance attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum IssuanceIdentity {
    Prepared {
        provider_identity: String,
        request_digest: String,
    },
    /// An old worker may have dispatched without recording a request. Preserve
    /// that uncertainty rather than inventing a digest or a no-send proof.
    LegacyUnobserved,
}

/// Recorded progress of a managed credential issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum IssuanceState {
    Unknown,
    Accepted,
}

/// Durable no-resend custody for a managed credential obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CredentialIssuance {
    pub operation_id: String,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub generation: u64,
    pub identity: IssuanceIdentity,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub owner_authority: Option<RetirementAuthorityVersion>,
    pub original_holder: String,
    pub original_fence: u64,
    pub created_at: String,
    pub next_check_at: String,
    pub state: IssuanceState,
}

// formal: core — Choose the exact retained issuance route using both recorded identities, state and generations. | credential_material_rules::issuance_resume
pub fn resume_credential_issuance(
    intent: &CredentialIssuance,
    sandbox: &Sandbox,
    operation_id: &str,
    generation: u64,
    admitted: bool,
) -> IssuanceResume {
    credential_material_rules::issuance_resume(
        IssuanceResumeIdentity {
            owner: intent.owner.as_str(),
            sandbox: intent.sandbox_id.as_str(),
            operation: &intent.operation_id,
            generation: intent.generation,
        },
        IssuanceResumeIdentity {
            owner: sandbox.owner.as_str(),
            sandbox: sandbox.id.as_str(),
            operation: operation_id,
            generation,
        },
        intent.state,
        admitted,
        sandbox.credential.key_generation,
    )
}

#[derive(Debug, Clone)]
pub struct CredentialMaterial {
    pub source: layer2_core::sandbox::SandboxCredentialSource,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub authority: SandboxCredentialAuthority,
    pub value: SecretValue,
    pub github_route: Option<layer3_adapter::GithubCredentialRoute>,
}

impl CredentialMaterial {
    // formal: core — Return the original material only after its existing owner, source and connection validation | credential_material_rules::material_owner
    pub fn into_owned_by(self, sandbox: &Sandbox) -> Result<Self, CredentialError> {
        if self.belongs_to(sandbox) {
            Ok(self)
        } else {
            Err(CredentialError::Security(
                "credential custody crossed its owner boundary".into(),
            ))
        }
    }

    // formal: core — Compare the recorded owner, source, authority, route and key value of custody and this mint. | credential_material_rules::mint_result_matches
    pub fn matches_mint(&self, minted: &Self) -> bool {
        credential_material_rules::mint_result_matches(
            self.mint_material_identity(),
            minted.mint_material_identity(),
        )
    }

    // formal: no decision — Borrow the exact persisted fields used for mint reconciliation.
    fn mint_material_identity(&self) -> MintMaterialIdentity<'_> {
        MintMaterialIdentity {
            owner: self.owner.as_str(),
            source: credential_source_identity(&self.source),
            authority: credential_authority_identity(&self.authority),
            route: self.github_route.as_ref().map(|route| MintRouteIdentity {
                service: &route.service_id,
                catalog: &route.catalog_id,
                alternatives: &route.other_services,
                repository: route
                    .repository_scope
                    .as_ref()
                    .map(|scope| MintRepositoryIdentity {
                        repository: &scope.repository,
                        required_scope: scope.required_scope,
                        manage_url: &scope.manage_url,
                    }),
            }),
            value: self.value.expose(),
        }
    }

    // formal: core — Compare both full identity projections before the existing source and connection validators. | credential_material::image_credential_matches_exact_custody
    pub fn qualifies_image_reopen(
        &self,
        sandbox: &Sandbox,
        authority: &SandboxCredentialAuthority,
    ) -> bool {
        credential_material_rules::image_credential_identity_matches(
            ImageCredentialIdentity {
                sandbox: self.sandbox_id.as_str(),
                owner: self.owner.as_str(),
                source: credential_source_identity(&self.source),
                authority: credential_authority_identity(&self.authority),
            },
            ImageCredentialIdentity {
                sandbox: sandbox.id.as_str(),
                owner: sandbox.owner.as_str(),
                source: credential_source_identity(&sandbox.credential.source),
                authority: credential_authority_identity(authority),
            },
        ) && self.matches_source()
            && self.matches_connection(sandbox)
    }

    // formal: core — Project exactly the retained Sandbox, owner and source before validating the opaque material and connection | credential_material_rules::material_owner
    pub fn belongs_to(&self, sandbox: &Sandbox) -> bool {
        self.matches_owner(sandbox) && self.matches_source() && self.matches_connection(sandbox)
    }

    // formal: core — Compare both original Sandbox, owner and source identities. | credential_material_rules::material_owner
    pub fn matches_owner(&self, sandbox: &Sandbox) -> bool {
        credential_material_rules::material_owner(
            MaterialOwner {
                sandbox: self.sandbox_id.as_str(),
                owner: self.owner.as_str(),
                source: credential_source_identity(&self.source),
            },
            MaterialOwner {
                sandbox: sandbox.id.as_str(),
                owner: sandbox.owner.as_str(),
                source: credential_source_identity(&sandbox.credential.source),
            },
        )
    }

    // formal: core — Apply credential_connection, the original Wire route validator and repository_scope_matches to the selected connection and route. | credential_material_rules::credential_connection
    pub fn matches_connection(&self, sandbox: &Sandbox) -> bool {
        let selected = sandbox
            .credential
            .selected_connection()
            .map(|selection| (selection.service.as_str(), selection.connection_id.as_str()));
        let route = self.github_route.as_ref();
        match credential_material_rules::credential_connection(
            selected,
            route.map(|route| route.service_id.as_str()),
        ) {
            CredentialRouteCheck::Absent => true,
            CredentialRouteCheck::Refuse => false,
            CredentialRouteCheck::Validate => route.is_some_and(|route| {
                route.is_valid()
                    && credential_material_rules::repository_scope_matches(
                        sandbox
                            .credential
                            .selected_repository_connection()
                            .map(repository_binding),
                        route
                            .repository_scope
                            .as_ref()
                            .map(|scope| (scope.repository.as_str(), scope.required_scope)),
                    )
            }),
        }
    }

    // formal: core — Use the original source validator, credential_route_allowed and credential_digest_check before comparing the computed digest. | credential_material_rules::credential_digest_check
    pub fn matches_source(&self) -> bool {
        use sha2::{Digest, Sha256};
        if !self.source.accepts(&self.authority) {
            return false;
        }
        let source = credential_source_identity(&self.source);
        let route = match credential_material_rules::credential_route_allowed(
            source,
            self.github_route.is_some(),
        ) {
            CredentialRouteCheck::Absent => true,
            CredentialRouteCheck::Refuse => false,
            CredentialRouteCheck::Validate => self
                .github_route
                .as_ref()
                .is_some_and(|route| route.is_valid()),
        };
        route
            && match credential_material_rules::credential_digest_check(
                source,
                &self.authority.provider_key_id,
            ) {
                CredentialDigestCheck::NoDigest => true,
                CredentialDigestCheck::Receipt(expected) => {
                    credential_material_rules::material_digest_matches(
                        expected,
                        &format!(
                            "provided-{:x}",
                            Sha256::digest(self.value.expose().as_bytes())
                        ),
                    )
                }
                CredentialDigestCheck::Bare(expected) => {
                    credential_material_rules::material_digest_matches(
                        expected,
                        &format!("{:x}", Sha256::digest(self.value.expose().as_bytes())),
                    )
                }
            }
    }
}

// formal: no decision — Borrow the original repository and preserve its typed requirement.
fn repository_binding(
    initial: &layer2_core::sandbox::InitialServiceConnection,
) -> credential_material_rules::RepositoryBinding<'_> {
    use credential_material_rules::RepositoryRequirement;
    credential_material_rules::RepositoryBinding {
        repository: &initial.repository,
        requirement: match initial.requirement {
            RepositoryCredentialRequirement::PublicRepositoryWrite => {
                RepositoryRequirement::PublicRepositoryWrite
            }
            RepositoryCredentialRequirement::PrivateRepositoryRead => {
                RepositoryRequirement::PrivateRepositoryRead
            }
        },
    }
}

// formal: no decision — Borrow each field and discriminant of the persisted source.
pub(crate) fn credential_source_identity(source: &SandboxCredentialSource) -> CredentialSourceIdentity<'_> {
    match source {
        SandboxCredentialSource::Managed => CredentialSourceIdentity::Managed,
        SandboxCredentialSource::ManagedConnection { initial } => {
            let layer2_core::sandbox::InitialServiceConnection {
                selection,
                requirement,
                repository,
            } = initial;
            let layer2_core::sandbox::ServiceConnectionSelection {
                service,
                connection_id,
            } = selection;
            let public_repository = match requirement {
                RepositoryCredentialRequirement::PublicRepositoryWrite => true,
                RepositoryCredentialRequirement::PrivateRepositoryRead => false,
            };
            CredentialSourceIdentity::ManagedConnection {
                service: service.as_str(),
                connection: connection_id,
                repository,
                public_repository,
            }
        }
        SandboxCredentialSource::Provided { key_sha256 } => {
            CredentialSourceIdentity::Provided { digest: key_sha256 }
        }
        SandboxCredentialSource::Binding {
            binding_id,
            tool_endpoint,
        } => CredentialSourceIdentity::Binding {
            id: binding_id,
            endpoint: tool_endpoint.as_deref(),
        },
    }
}

// formal: no decision — Borrow all six fields of the persisted authority.
pub(crate) fn credential_authority_identity(
    authority: &SandboxCredentialAuthority,
) -> CredentialAuthorityIdentity<'_> {
    let SandboxCredentialAuthority {
        generation,
        provider_key_id,
        provider_state_version,
        issued_at,
        expires_at,
        grant_fingerprint,
    } = authority;
    CredentialAuthorityIdentity {
        generation: *generation,
        provider_key_id,
        provider_state_version: *provider_state_version,
        issued_at,
        expires_at,
        grant_fingerprint,
    }
}

/// Non-secret outbox entry for a provider key which lost a custody race.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialRevocation {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub provider_key_id: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CredentialCustodyError {
    #[cfg_attr(not(verus_keep_ghost), error("credential generation already exists"))]
    Duplicate,
    #[cfg_attr(not(verus_keep_ghost), error("credential custody unavailable: {0}"))]
    Unavailable(String),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("stored credential custody is not usable: {0}")
    )]
    Corrupt(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CredentialError {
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
pub struct RetirementAuthorityObservation {
    pub version: RetirementAuthorityVersion,
    pub consent_scope: [u8; 32],
}

impl From<RetirementAuthorityVersion> for RetirementVersion {
    // formal: no decision — Copy all four original authority fields.
    fn from(version: RetirementAuthorityVersion) -> Self {
        let RetirementAuthorityVersion {
            grant,
            scope,
            granted_at_ms,
            token_generation,
        } = version;
        Self {
            grant,
            scope,
            granted_at_ms,
            token_generation,
        }
    }
}

impl From<RetirementVersion> for RetirementAuthorityVersion {
    // formal: no decision — Copy the authority selected by the retirement rule.
    fn from(version: RetirementVersion) -> Self {
        let RetirementVersion {
            grant,
            scope,
            granted_at_ms,
            token_generation,
        } = version;
        Self {
            grant,
            scope,
            granted_at_ms,
            token_generation,
        }
    }
}

// formal: core — Apply retirement_verdict and retirement_replacement to the original admission, baseline, observation and Layer 2 replacement result. | credential_material_rules::retirement_verdict
pub fn verify_retirement_admission(
    recovery: RetirementCredentialRecovery,
    baseline: Option<RetirementAuthorityVersion>,
    observed: Option<RetirementAuthorityObservation>,
) -> Result<(), CredentialError> {
    match credential_material_rules::retirement_verdict(
        recovery.admitted.map(Into::into),
        baseline.map(Into::into),
        observed.map(|proof| (proof.version.into(), proof.consent_scope)),
    ) {
        RetirementVerdict::Unverified => Err(CredentialError::Security(
            "retirement credential scope could not be verified".into(),
        )),
        RetirementVerdict::Admitted => Ok(()),
        RetirementVerdict::Renew(renewal) => Err(retirement_renewal_error(renewal)),
        RetirementVerdict::CheckReplacement { observed, renewal } => {
            let replacement = recovery.replacement_admission(observed.into());
            Err(
                match credential_material_rules::retirement_replacement(
                    replacement,
                    observed,
                    renewal,
                ) {
                    Ok(replacement) => {
                        CredentialError::RetirementAuthorityReplaced(replacement.into())
                    }
                    Err(renewal) => retirement_renewal_error(renewal),
                },
            )
        }
    }
}

// formal: no decision — Convert the selected renewal authority into the existing error.
fn retirement_renewal_error(renewal: RetirementRenewal) -> CredentialError {
    CredentialError::OwnerReauthorization {
        previous: renewal.previous.into(),
        missing: renewal.missing,
    }
}

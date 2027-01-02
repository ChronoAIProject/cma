//! Renewal and revocation use the exact owner consent for this scope revision.
pub(crate) use super::key_scope::{credential_key_scope, CredentialKeyScope};
use super::*;
use crate::{auth::AuthState, store::MongoSandboxStore};
use cma_auth::auth::owner_renewal_rules::ApprovalBearerRoute;
use layer2_core::sandbox::agent_io::CommandAuthorizationError;
use layer2_core::{sandbox::RetirementAuthorityVersion, ServiceId};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(crate) struct ServiceAccessOwnerTokens {
    auth: Arc<AuthState>,
    store: Arc<MongoSandboxStore>,
}

impl ServiceAccessOwnerTokens {
    pub(crate) fn new(auth: Arc<AuthState>, store: Arc<MongoSandboxStore>) -> Arc<Self> {
        Arc::new(Self { auth, store })
    }
}

#[async_trait::async_trait]
impl OwnerTokenSource for ServiceAccessOwnerTokens {
    async fn retirement_access(
        &self,
        owner: &SubjectId,
    ) -> Option<cma_auth::person_access::StoredAccess> {
        self.auth.retirement_access(owner).await
    }

    async fn return_access_for_erasure(
        &self,
        deletion: &layer2_core::account_deletion::AccountDeletion,
    ) -> Result<(), String> {
        OwnerTokenSource::return_access_for_erasure(self.auth.as_ref(), deletion).await
    }

    async fn retirement_baseline(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<RetirementAuthorityVersion>, CredentialError> {
        if !self.auth.service_authorization_recovery_available() {
            return Ok(None);
        }
        let generation = self
            .auth
            .retirement_token_generation(&sandbox.owner)
            .await
            .map_err(|_| evidence_unavailable())?;
        Ok(Some(RetirementAuthorityVersion {
            grant: [0; 16],
            scope: retirement_scope(&effective_credential_services(sandbox)),
            granted_at_ms: 0,
            token_generation: Some(generation),
        }))
    }

    async fn retirement_token(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.token_for(&sandbox.owner).await
    }

    async fn retirement_authority_version(
        &self,
        sandbox: &Sandbox,
        token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        let required = effective_credential_services(sandbox);
        let observed = self
            .auth
            .retirement_authority_version(&sandbox.owner, token, &required)
            .await
            .map_err(|_| evidence_unavailable())?;
        Ok(observed.map(|version| RetirementAuthorityObservation {
            consent_scope: version.scope,
            version: RetirementAuthorityVersion {
                scope: retirement_scope(&required),
                ..version
            },
        }))
    }

    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        self.auth.token_for(owner).await
    }

    // formal: core — Load the exact persisted scope before opening its renewal path. | owner_renewal_rules::approval_bearer_route
    async fn maintenance_owner_token(
        &self,
        sandbox: &Sandbox,
        clock: &(dyn Fn() -> SystemTime + Sync),
    ) -> Result<MaintenanceOwnerToken, CredentialError> {
        let approval = self
            .store
            .credential_scope_approval(sandbox)
            .await
            .map_err(|error| match error {
                layer2_core::sandbox::agent_access::AgentAccessError::Forbidden => {
                    CredentialError::RenewalApprovalRequired
                }
                _ => CredentialError::RenewalAuthorityUnavailable,
            })?;
        let route = self
            .auth
            .owner_approval_bearer_route(
                approval.as_ref().map(|approval| &approval.authority),
                clock(),
            )
            .map_err(renewal_authority_error)?;
        match route {
            ApprovalBearerRoute::Refused => return Err(CredentialError::RenewalApprovalRequired),
            ApprovalBearerRoute::Boundary => {
                return Err(CredentialError::RenewalAuthorityUnavailable)
            }
            ApprovalBearerRoute::Ordinary => {
                return Ok(MaintenanceOwnerToken {
                    value: self
                        .token_for(&sandbox.owner)
                        .await
                        .map_err(CredentialError::Unavailable)?
                        .ok_or(CredentialError::RenewalApprovalRequired)?,
                    expired_api_approval: None,
                });
            }
            ApprovalBearerRoute::Live => {
                let approval = approval.ok_or(CredentialError::RenewalApprovalRequired)?;
                let (_, value) = match self
                    .auth
                    .retained_owner_service_authority(&sandbox.owner, &approval.authority)
                    .await
                {
                    Ok(value) => value,
                    Err(CommandAuthorizationError::Revoked) => {
                        // A read that crossed expiry may report revoked even when
                        // the lasting authority is still valid. Recheck on the next claim.
                        let route = self
                            .auth
                            .owner_approval_bearer_route(Some(&approval.authority), clock())
                            .map_err(renewal_authority_error)?;
                        return Err(if cma_auth::auth::owner_renewal_rules::live_approval_refusal_should_defer(route) {
                            CredentialError::RenewalAuthorityUnavailable
                        } else {
                            CredentialError::RenewalApprovalRequired
                        });
                    }
                    Err(error) => return Err(renewal_authority_error(error)),
                };
                return Ok(MaintenanceOwnerToken {
                    value,
                    expired_api_approval: None,
                });
            }
            ApprovalBearerRoute::Expired => {}
        }
        let approval = approval.ok_or(CredentialError::RenewalApprovalRequired)?;
        let approved_ms = approval
            .approved_at
            .as_deref()
            .and_then(layer2_core::seconds_from_rfc3339)
            .and_then(|seconds| i64::try_from(seconds).ok()?.checked_mul(1_000))
            .ok_or(CredentialError::RenewalApprovalRequired)?;
        let value = self
            .auth
            .sandbox_renewal_owner_token(&sandbox.owner)
            .await
            .map_err(renewal_authority_error)?;
        Ok(MaintenanceOwnerToken {
            value,
            expired_api_approval: Some(ExpiredApiApproval {
                approved_ms,
                consent_id: approval.provider_consent_id,
            }),
        })
    }

    async fn require_renewal_scope(
        &self,
        sandbox: &Sandbox,
        token: &SecretValue,
        approval: ExpiredApiApproval,
        required: &BTreeSet<ServiceId>,
    ) -> Result<(), CredentialError> {
        self.auth
            .require_sandbox_renewal_authority(
                &sandbox.owner,
                token,
                approval.approved_ms,
                approval.consent_id,
                required,
            )
            .await
            .map_err(renewal_authority_error)
    }

    async fn token_for_sandbox(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.preparation_authority(sandbox)
            .await
            .map(|(token, _)| token)
    }

    async fn preparation_authority(
        &self,
        sandbox: &Sandbox,
    ) -> Result<(Option<SecretValue>, Option<&AuthState>), String> {
        let authority = self
            .store
            .credential_scope_authorization(sandbox)
            .await
            .map_err(|_| "service scope consent could not be read".to_owned())?;
        if let Some(authority) =
            authority.filter(|value| value.authority_id.starts_with("owner-api:"))
        {
            return self.auth.retained_owner_service_authority(&sandbox.owner, &authority).await
                .map(|(_, token)| (Some(token), None))
                .map_err(|_| "owner_service_authority_required: renew consent with a current owner access token".into());
        }
        Ok((
            self.token_for(&sandbox.owner).await?,
            Some(self.auth.as_ref()),
        ))
    }
}

fn renewal_authority_error(error: CommandAuthorizationError) -> CredentialError {
    match error {
        CommandAuthorizationError::Unavailable => CredentialError::RenewalAuthorityUnavailable,
        CommandAuthorizationError::Revoked | CommandAuthorizationError::RenewalRequired => {
            CredentialError::RenewalApprovalRequired
        }
    }
}

// formal: blocked — Compare the issuance generation and stored digest to the current consent set. | cross-crate call | cma-auth proves consent_targets::key_scope, retirement_custody::issuance_reference and retirement_custody::generation_floor. CMA hashes the consent targets only on request. | store::native_retirement_action::capture::tests::seal_preserves_migrated_debt_when_the_native_counter_starts_at_its_fence
pub(crate) fn issuance_connection_ref(
    sandbox: &Sandbox,
    issuance: &crate::sandbox::CredentialIssuance,
) -> Option<String> {
    let scope = credential_key_scope(sandbox);
    use cma_auth::retirement_custody::{issuance_reference, Reference};
    let state = &sandbox.credential;
    let mut digest = None;
    loop {
        match issuance_reference(
            scope.connection.as_ref().map(|s| s.connection_id.as_str()),
            issuance.owner_authority.as_ref().map(|a| &a.scope),
            state
                .service_scope
                .as_ref()
                .map(|s| s.credential_generation_floor),
            state
                .service_grants
                .last()
                .map(|g| g.credential_generation_floor),
            issuance.generation,
            digest.as_ref(),
        ) {
            Reference::Absent => return None,
            Reference::HashConsent => digest = Some(retirement_scope(&scope.consent)),
            Reference::Selected(id) => return Some(id.to_owned()),
        }
    }
}

// formal: no decision — Forward the consent set for the two retirement observations.
fn effective_credential_services(sandbox: &Sandbox) -> BTreeSet<ServiceId> {
    credential_key_scope(sandbox).consent
}

fn retirement_scope(required: &BTreeSet<ServiceId>) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"cma-retirement-service-scope-v1");
    for service in required {
        let value = service.as_str().as_bytes();
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value);
    }
    digest.finalize().into()
}

fn evidence_unavailable() -> CredentialError {
    CredentialError::Unavailable("owner reauthorization evidence is unavailable".into())
}

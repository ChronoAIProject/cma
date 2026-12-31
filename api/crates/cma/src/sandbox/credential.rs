use std::sync::Arc;
use std::time::SystemTime;

use cma_sandbox_ops::credential_owner_tokens::{self, CredentialScopeStore};
use cma_sandbox_ops::credential_provided::{self, SuppliedCredentialStore};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
use layer2_core::sandbox::binding::{
    BindingCredentialCustody, ProvidedCredential, ProviderBinding,
};
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority};
use layer2_core::{rfc3339_at, CoreError, SandboxId, ServiceId, SubjectId};

use crate::auth::keys::{KeyIssuer, KeyIssuerError};
use crate::auth::persistence::SecretValue;

mod contracts;
mod issuance;
#[cfg(test)]
pub(crate) use issuance::IssuanceObservation;
pub(crate) use issuance::{CredentialIssuance, IssuanceIdentity, IssuanceState};
mod retirement_reauthorization;
pub(crate) use contracts::*;
#[cfg(test)]
use retirement_reauthorization::retain_strongest_refusal;

pub(crate) struct ManagedSandboxCredentials {
    issuer: Arc<KeyIssuer>,
    tokens: Arc<dyn OwnerTokenSource>,
    custody: Arc<dyn SandboxCredentialCustody>,
    exact_connections: Option<Arc<crate::trigger::CmaServiceConnectionBroker>>,
    retirement_reauthorization_enabled: bool,
}

impl ManagedSandboxCredentials {
    pub(crate) fn new<T, C>(issuer: Arc<KeyIssuer>, tokens: Arc<T>, custody: Arc<C>) -> Arc<Self>
    where
        T: OwnerTokenSource + 'static,
        C: SandboxCredentialCustody + 'static,
    {
        Arc::new(Self {
            issuer,
            tokens,
            custody,
            exact_connections: None,
            retirement_reauthorization_enabled: false,
        })
    }

    pub(crate) fn with_exact_connections(
        mut self: Arc<Self>,
        broker: Arc<crate::trigger::CmaServiceConnectionBroker>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("credential controller is configured before use")
            .exact_connections = Some(broker);
        self
    }

    async fn owner_token(&self, sandbox: &Sandbox) -> Result<SecretValue, CredentialError> {
        self.tokens
            .token_for_sandbox(sandbox)
            .await
            .map_err(CredentialError::Unavailable)?
            .ok_or_else(|| {
                CredentialError::Security("the owner has no renewable NyxID authority".into())
            })
    }

    #[cfg(test)]
    async fn settle_queued(&self, sandbox: &Sandbox) -> Result<(), CredentialError> {
        let revocations = self
            .custody
            .revocations(&sandbox.id)
            .await
            .map_err(custody_error)?;
        if revocations.is_empty() {
            return Ok(());
        }
        if revocations.iter().any(|revocation| {
            revocation.sandbox_id != sandbox.id || revocation.owner != sandbox.owner
        }) {
            return Err(CredentialError::Security(
                "credential revocation crossed its sandbox boundary".into(),
            ));
        }
        if !sandbox.credential.source.is_managed() {
            for revocation in revocations {
                self.custody
                    .delete_revocation(&sandbox.id, &revocation.provider_key_id)
                    .await
                    .map_err(custody_error)?;
            }
            return Ok(());
        }
        let recovery = sandbox.work.retirement_credential_recovery.is_some()
            || self.uses_retirement_reauthorization(sandbox);
        let token = if recovery {
            None
        } else {
            Some(self.owner_token(sandbox).await?)
        };
        let mut failure = None;
        for revocation in revocations {
            if let Some(token) = &token {
                self.issuer
                    .revoke(&revocation.provider_key_id, token.expose())
                    .await
                    .map_err(classify_issuer)?;
            } else if let Err(error) = self
                .revoke_managed_key(sandbox, &revocation.provider_key_id)
                .await
            {
                retain_strongest_refusal(&mut failure, error);
                continue;
            }
            self.custody
                .delete_revocation(&sandbox.id, &revocation.provider_key_id)
                .await
                .map_err(custody_error)?;
        }
        failure.map_or(Ok(()), Err)
    }
}

#[async_trait::async_trait]
impl SandboxCredentialController for ManagedSandboxCredentials {
    fn uses_retirement_reauthorization(&self, sandbox: &Sandbox) -> bool {
        self.retirement_reauthorization_enabled && sandbox.allows_retirement_credential_recovery()
    }

    #[cfg(test)]
    async fn issue(
        &self,
        sandbox: &Sandbox,
        generation: u64,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        if sandbox.validate().is_err()
            || generation <= sandbox.credential.service_access_generation_floor()
        {
            return Err(CredentialError::Security(
                "credential generation does not cover the current service access".into(),
            ));
        }
        if sandbox
            .credential
            .service_scope
            .as_ref()
            .is_some_and(|scope| scope.connection.is_some())
            && self.exact_connections.is_none()
        {
            return Err(CredentialError::Unavailable(
                "selected connection issuance is unavailable".into(),
            ));
        }
        if sandbox.work.authority_protocol.is_some()
            || self
                .custody
                .requires_no_resend(sandbox)
                .await
                .map_err(custody_error)?
        {
            return self.issue_protected(sandbox, generation, now).await;
        }
        self.settle_queued(sandbox).await?;
        if let Some(existing) = self.material(&sandbox.id, generation).await? {
            return existing.into_owned_by(sandbox);
        }
        if !sandbox.credential.source.is_managed() {
            return Err(CredentialError::Security(
                "provided credential is absent from custody".into(),
            ));
        }
        tracing::warn!(sandbox_id = %sandbox.id, generation,
            reason = "protected_work_authority_required",
            "Managed credential issuance refused");
        Err(CredentialError::Unavailable(
            "managed credential issuance requires protected work authority".into(),
        ))
    }

    async fn material(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError> {
        self.custody
            .get(sandbox_id, generation)
            .await
            .map_err(custody_error)
    }

    #[cfg(test)]
    async fn custodied(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialMaterial>, CredentialError> {
        self.custody.list(sandbox_id).await.map_err(custody_error)
    }

    #[cfg(test)]
    async fn forget(&self, sandbox_id: &SandboxId, generation: u64) -> Result<(), CredentialError> {
        self.custody
            .delete(sandbox_id, generation)
            .await
            .map_err(custody_error)
    }

    async fn revoke(
        &self,
        sandbox: &Sandbox,
        provider_key_id: &str,
    ) -> Result<(), CredentialError> {
        if !sandbox.credential.source.is_managed() {
            return Ok(());
        }
        self.revoke_managed_key(sandbox, provider_key_id).await
    }

    #[cfg(test)]
    async fn settle_revocations(&self, sandbox: &Sandbox) -> Result<(), CredentialError> {
        if let Some(intent) = self
            .custody
            .issuance(sandbox)
            .await
            .map_err(custody_error)?
        {
            if intent.sandbox_id != sandbox.id
                || intent.owner != sandbox.owner
                || !sandbox.credential.source.is_managed()
            {
                return Err(CredentialError::Security(
                    "credential obligation changed owner or source".into(),
                ));
            }
            if intent.state == IssuanceState::Unknown {
                return Err(CredentialError::Uncertain);
            }
        }
        self.settle_queued(sandbox).await
    }
}

fn custody_error(error: CredentialCustodyError) -> CredentialError {
    match error {
        CredentialCustodyError::Unavailable(detail) => CredentialError::Unavailable(detail),
        CredentialCustodyError::Duplicate => {
            CredentialError::Unavailable("credential generation conflict".into())
        }
        CredentialCustodyError::Corrupt(detail) => CredentialError::Security(detail),
    }
}

fn classify_issuer(error: KeyIssuerError) -> CredentialError {
    match error {
        KeyIssuerError::ServiceNotGranted(service) => CredentialError::ServiceNotGranted(service),
        KeyIssuerError::Unavailable(detail) => CredentialError::Unavailable(detail),
        KeyIssuerError::Refused(status)
            if cma_sandbox_ops::credential_material_rules::issuer_retryable_status(status) =>
        {
            CredentialError::Unavailable(format!("identity service returned HTTP {status}"))
        }
        KeyIssuerError::Refused(status) => {
            CredentialError::Security(format!("identity service returned HTTP {status}"))
        }
        other => CredentialError::Security(other.to_string()),
    }
}

#[async_trait::async_trait]
impl BindingCredentialCustody for ManagedSandboxCredentials {
    // formal: core — Construct the original supplied material, then retain it through the existing custody port. | credential_provided::provided_material
    async fn retain(
        &self,
        sandbox_id: &SandboxId,
        owner: &SubjectId,
        services: &[ServiceId],
        credential: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        let material = Self::provided_material(sandbox_id, owner, services, credential)?;
        credential_provided::retain_supplied(&SuppliedCustody(self.custody.as_ref()), material)
            .await
    }
}

struct SuppliedCustody<'a>(&'a dyn SandboxCredentialCustody);

#[async_trait::async_trait]
impl SuppliedCredentialStore for SuppliedCustody<'_> {
    // formal: no decision — Forward the supplied record unchanged to the existing custody writer
    async fn insert(&self, material: CredentialMaterial) -> Result<(), CredentialCustodyError> {
        self.0.insert(material).await
    }

    // formal: no decision — Forward the original Sandbox ID and generation to the existing custody reader
    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError> {
        self.0.get(sandbox_id, generation).await
    }
}

impl ManagedSandboxCredentials {
    // formal: core — Forward the original binding and credential to Sandbox Ops. | credential_provided::binding_material
    pub(crate) fn binding_material(
        binding: &ProviderBinding,
        credential: &ProvidedCredential,
    ) -> Result<CredentialMaterial, CoreError> {
        credential_provided::binding_material(binding, credential)
    }

    // formal: core — Forward the supplied identity, services and credential to Sandbox Ops. | credential_provided::provided_material
    pub(crate) fn provided_material(
        sandbox_id: &SandboxId,
        owner: &SubjectId,
        services: &[ServiceId],
        credential: &ProvidedCredential,
    ) -> Result<CredentialMaterial, CoreError> {
        credential_provided::provided_material(sandbox_id, owner, services, credential)
    }
}

pub(crate) type ServiceAccessOwnerTokens =
    credential_owner_tokens::ServiceAccessOwnerTokens<crate::store::MongoSandboxStore>;

#[async_trait::async_trait]
impl CredentialScopeStore for crate::store::MongoSandboxStore {
    // formal: no decision — Read the current Sandbox consent through the existing store.
    async fn credential_scope_authorization(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<AgentAuthorizationRevision>, AgentAccessError> {
        Self::credential_scope_authorization(self, sandbox).await
    }
}

#[async_trait::async_trait]
impl OwnerTokenSource for ServiceAccessOwnerTokens {
    // formal: core — Forward the exact Sandbox to the shared retirement baseline. | credential_owner_tokens::retirement_owner_for_baseline
    async fn retirement_baseline(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<layer2_core::sandbox::RetirementAuthorityVersion>, CredentialError> {
        self.read_retirement_baseline(sandbox).await
    }

    // formal: no decision — Pass the original Sandbox owner to the existing token lookup.
    async fn retirement_token(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.read_owner_token(&sandbox.owner).await
    }

    // formal: core — Forward the exact Sandbox and token to the shared retirement observation. | credential_owner_tokens::retirement_service_replacement
    async fn retirement_authority_version(
        &self,
        sandbox: &Sandbox,
        token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        self.observe_retirement_authority(sandbox, token).await
    }

    // formal: no decision — Forward the original owner to the shared token lookup.
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        self.read_owner_token(owner).await
    }

    // formal: core — Forward the original Sandbox to shared retained-grant selection. | credential_owner_tokens::retained_owner_api
    async fn token_for_sandbox(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.read_sandbox_owner_token(sandbox).await
    }
}

#[cfg(test)]
#[path = "credential_tests.rs"]
pub(in crate::sandbox) mod tests;

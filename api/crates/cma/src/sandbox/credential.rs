use std::sync::Arc;
use std::time::SystemTime;

use cma_sandbox_ops::credential_replay::{
    material_owner, MaterialOwner, MaterialOwnerAction, MaterialOwnerObservations, MaterialSource,
};
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority};
use layer2_core::{rfc3339_at, SandboxId, SubjectId};

use crate::auth::keys::{KeyIssuer, KeyIssuerError};
use crate::auth::persistence::SecretValue;

mod contracts;
mod issuance;
mod maintenance_rules;
#[cfg(test)]
pub(crate) use issuance::IssuanceObservation;
pub(crate) use issuance::{CredentialIssuance, IssuanceIdentity, IssuanceState};
use maintenance_rules::{
    issuer_http_refusal, maintenance_preparation_result, IssuerRefusal, PreparationOutcome,
};
pub(crate) mod owner_tokens;
mod provided;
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

    // formal: blocked — Await OwnerTokenSource authority and KeyIssuer::revoke; check debt with renewal_revocation_debt_is_retained. | maintenance_rules::issuer_http_refusal
    pub(crate) async fn revoke_for_maintenance(
        &self,
        sandbox: &Sandbox,
        debt: &layer2_core::sandbox::SandboxRevokeDebt,
        prepare_by: tokio::time::Instant,
    ) -> Result<(), CredentialError> {
        let retained: Vec<_> = sandbox
            .credential
            .revoke_debt
            .iter()
            .map(|debt| (debt.provider_key_id.as_str(), debt.queued_at.as_str()))
            .collect();
        if !cma_auth::auth::owner_renewal_rules::renewal_revocation_debt_is_retained(
            (debt.provider_key_id.as_str(), debt.queued_at.as_str()),
            &retained,
        ) {
            return Err(CredentialError::Uncertain);
        }
        let authority = maintenance_preparation(prepare_by, async {
            let authority = self
                .tokens
                .maintenance_owner_token(sandbox, &SystemTime::now)
                .await?;
            if let Some(approval) = authority.expired_api_approval {
                self.tokens
                    .require_renewal_scope(
                        sandbox,
                        &authority.value,
                        approval,
                        &std::collections::BTreeSet::new(),
                    )
                    .await?;
            }
            Ok(authority)
        })
        .await?;
        self.issuer
            .revoke(&debt.provider_key_id, authority.value.expose())
            .await
            .map_err(|error| match error {
                KeyIssuerError::Refused(status) => credential_http_refusal(status, true),
                error => classify_issuer(error),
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
            return owned_material(existing, sandbox);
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

// formal: blocked — Qualify the original credential material before replay or provider use. | Stored credential and connection records, with existing secret digest validation | material_owner selects the original ownership, source, material and connection read order and stops at the first mismatch. | sandbox::credential::issuance::fingerprint::tests::retained_material_replay_keeps_the_original_refusal_order
fn owned_material(
    material: CredentialMaterial,
    sandbox: &Sandbox,
) -> Result<CredentialMaterial, CredentialError> {
    let actual = MaterialOwner {
        owner: material.owner.as_str(),
        sandbox: material.sandbox_id.as_str(),
    };
    let expected = MaterialOwner {
        owner: sandbox.owner.as_str(),
        sandbox: sandbox.id.as_str(),
    };
    let mut observed = MaterialOwnerObservations::default();
    loop {
        match material_owner(&actual, &expected, observed) {
            MaterialOwnerAction::Refuse => {
                return Err(CredentialError::Security(
                    "credential custody crossed its owner boundary".into(),
                ));
            }
            MaterialOwnerAction::ReadSource => {
                observed.source = Some((
                    material_source(&material.source),
                    material_source(&sandbox.credential.source),
                ));
            }
            MaterialOwnerAction::ReadMaterial => observed.material = Some(material.matches_source()),
            MaterialOwnerAction::ReadConnection => {
                observed.connection = Some(material.matches_connection(sandbox));
            }
            MaterialOwnerAction::Accept => return Ok(material),
        }
    }
}

// formal: blocked — Borrow the exact stored credential source fields for the Ops custody check. | cross-crate credential source representation | material_owner compares the supplied source variant and fields after exact owner and Sandbox identity. | sandbox::credential::issuance::fingerprint::tests::retained_material_replay_keeps_the_original_refusal_order
fn material_source(source: &layer2_core::sandbox::SandboxCredentialSource) -> MaterialSource<'_> {
    use layer2_core::sandbox::{RepositoryCredentialRequirement, SandboxCredentialSource};
    match source {
        SandboxCredentialSource::Managed => MaterialSource::Managed,
        SandboxCredentialSource::ManagedConnection { initial } => MaterialSource::ManagedConnection {
            service: initial.selection.service.as_str(),
            connection: &initial.selection.connection_id,
            repository: &initial.repository,
            public_write: matches!(
                initial.requirement,
                RepositoryCredentialRequirement::PublicRepositoryWrite
            ),
        },
        SandboxCredentialSource::Binding { binding_id, tool_endpoint } => MaterialSource::Binding {
            id: binding_id,
            tool_endpoint: tool_endpoint.as_deref(),
        },
        SandboxCredentialSource::Provided { key_sha256 } => MaterialSource::Provided { key_sha256 },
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

// formal: blocked — Await tokio::time::timeout_at on effects preceding a provider mutation. | maintenance_rules::maintenance_preparation_result
async fn maintenance_preparation<T>(
    deadline: tokio::time::Instant,
    prepare: impl std::future::Future<Output = Result<T, CredentialError>>,
) -> Result<T, CredentialError> {
    let outcome = match tokio::time::timeout_at(deadline, prepare).await {
        Err(_) => PreparationOutcome::Elapsed,
        Ok(Err(CredentialError::Unavailable(_))) => PreparationOutcome::DependencyUnavailable,
        Ok(result) => PreparationOutcome::Completed(result),
    };
    maintenance_preparation_result(outcome, CredentialError::RenewalAuthorityUnavailable)
}

// formal: core — Render the selected provider HTTP refusal with its original error detail. | maintenance_rules::issuer_http_refusal
fn credential_http_refusal(status: u16, maintenance_revoke: bool) -> CredentialError {
    match issuer_http_refusal(status, maintenance_revoke) {
        IssuerRefusal::ApprovalRequired => CredentialError::RenewalApprovalRequired,
        IssuerRefusal::Unavailable => {
            CredentialError::Unavailable(format!("identity service returned HTTP {status}"))
        }
        IssuerRefusal::Security => {
            CredentialError::Security(format!("identity service returned HTTP {status}"))
        }
    }
}

fn classify_issuer(error: KeyIssuerError) -> CredentialError {
    match error {
        KeyIssuerError::ServiceNotGranted(service) => CredentialError::ServiceNotGranted(service),
        KeyIssuerError::Unavailable(detail) => CredentialError::Unavailable(detail),
        KeyIssuerError::Refused(status) => credential_http_refusal(status, false),
        other => CredentialError::Security(other.to_string()),
    }
}

#[cfg(test)]
#[path = "credential_tests.rs"]
pub(in crate::sandbox) mod tests;

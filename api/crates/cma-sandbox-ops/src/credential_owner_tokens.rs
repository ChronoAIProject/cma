//! Owner authority and exact service scope for Sandbox credential work.

use std::collections::BTreeSet;
use std::sync::Arc;

use cma_auth::{auth::AuthState, SecretValue};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
use layer2_core::sandbox::{RetirementAuthorityVersion, Sandbox};
use layer2_core::{ServiceId, SubjectId};
use sha2::{Digest, Sha256};

use crate::credential_material::{
    CredentialError, CredentialIssuance, RetirementAuthorityObservation,
};
use crate::credential_material_rules::issuance_scope_current;
use crate::rules::byte_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_owner_tokens_spec.rs");

#[async_trait::async_trait]
pub trait CredentialScopeStore: Send + Sync {
    async fn credential_scope_authorization(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<AgentAuthorizationRevision>, AgentAccessError>;
}

pub struct ServiceAccessOwnerTokens<Store> {
    auth: Arc<AuthState>,
    store: Arc<Store>,
}

impl<Store: CredentialScopeStore> ServiceAccessOwnerTokens<Store> {
    // formal: no decision — Retain the original authentication and consent store handles.
    pub fn new(auth: Arc<AuthState>, store: Arc<Store>) -> Arc<Self> {
        Arc::new(Self { auth, store })
    }

    // formal: core — Read the original token generation only when recovery exists, then frame the original service scope. | credential_owner_tokens::retirement_owner_for_baseline
    pub async fn read_retirement_baseline(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<RetirementAuthorityVersion>, CredentialError> {
        let Some(owner) = retirement_owner_for_baseline(
            self.auth.service_authorization_recovery_available(),
            &sandbox.owner,
        ) else {
            return Ok(None);
        };
        let generation = self
            .auth
            .retirement_token_generation(owner)
            .await
            .map_err(|_| evidence_unavailable())?;
        Ok(Some(RetirementAuthorityVersion {
            grant: [0; 16],
            scope: retirement_scope(&retirement_services(sandbox)),
            granted_at_ms: 0,
            token_generation: Some(generation),
        }))
    }

    // formal: core — Observe the original owner, token and qualified service scope, then preserve the provider scope alongside the local scope. | credential_owner_tokens::retirement_service_replacement
    pub async fn observe_retirement_authority(
        &self,
        sandbox: &Sandbox,
        token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        let required = retirement_services(sandbox);
        let observed = self
            .auth
            .retirement_authority_version(&sandbox.owner, token, &required)
            .await
            .map_err(|_| evidence_unavailable())?;
        Ok(observed.map(|version| {
            let consent_scope = version.scope;
            let scope = retirement_scope(&required);
            RetirementAuthorityObservation {
                consent_scope,
                version: RetirementAuthorityVersion { scope, ..version },
            }
        }))
    }

    // formal: no decision — Forward the original owner to Auth and retain its existing textual error.
    pub async fn read_owner_token(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        self.auth
            .delegated_credential_for(owner)
            .await
            .map_err(|error| error.to_string())
    }

    // formal: core — Use exact retained API authority only for its original namespace. A failed read or grant never falls back to the owner token. | credential_owner_tokens::retained_owner_api
    pub async fn read_sandbox_owner_token(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<SecretValue>, String> {
        let authority = self
            .store
            .credential_scope_authorization(sandbox)
            .await
            .map_err(|_| "service scope consent could not be read".to_owned())?;
        let api_authority = retained_owner_api(
            authority
                .as_ref()
                .map(|value| value.authority_id.as_bytes()),
        );
        if let (Some(authority), true) = (authority, api_authority) {
            return self.auth.retained_owner_service_authority(&sandbox.owner, &authority).await
                .map(|(_, token)| Some(token))
                .map_err(|_| "owner_service_authority_required: renew consent with a current owner access token".into());
        }
        self.read_owner_token(&sandbox.owner).await
    }
}

// formal: core — Return the original selected connection only for the exact retained scope and generation. | credential_material_rules::issuance_scope_current
pub fn issuance_connection_ref(sandbox: &Sandbox, issuance: &CredentialIssuance) -> Option<String> {
    let selected = sandbox.credential.selected_connection()?;
    let original = issuance.owner_authority?;
    let generation_floor = sandbox.credential.service_access_generation_floor();
    let required_scope = retirement_scope(&retirement_services(sandbox));
    issuance_scope_current(
        issuance.generation,
        generation_floor,
        &original.scope,
        &required_scope,
    )
    .then(|| selected.connection_id.clone())
}

// formal: core — Preserve all effective scopes, substituting only the selected service's exact connection ID. | credential_owner_tokens::retirement_service_replacement
fn retirement_services(sandbox: &Sandbox) -> BTreeSet<ServiceId> {
    let selected = sandbox.credential.selected_connection().map(|connection| {
        (
            connection.service.as_str(),
            connection.connection_id.as_str(),
        )
    });
    sandbox
        .credential
        .effective_reaches()
        .into_iter()
        .map(
            |service| match retirement_service_replacement(service.as_str(), selected) {
                Some(connection) => ServiceId::new(connection),
                None => service,
            },
        )
        .collect()
}

// formal: core — Hash each original ordered scope under the existing domain and exact length framing. | credential_owner_tokens::retirement_scope_entry
fn retirement_scope(required: &BTreeSet<ServiceId>) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"cma-retirement-service-scope-v1");
    for service in required {
        let (length, value) = retirement_scope_entry(service.as_str().as_bytes());
        digest.update(length.to_be_bytes());
        digest.update(value);
    }
    digest.finalize().into()
}

// formal: no decision — Construct the original fixed evidence error.
fn evidence_unavailable() -> CredentialError {
    CredentialError::Unavailable("owner reauthorization evidence is unavailable".into())
}

// Rule — A stored authority selects retained owner API custody exactly when it starts with the owner API prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_owner_api_rule(authority, result)))]
pub fn retained_owner_api(authority: Option<&[u8]>) -> bool {
    match authority {
        Some(authority) => byte_prefix(authority, b"owner-api:"),
        None => false,
    }
}

// Rule — Scope renewal substitutes the selected connection only for its exact service ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_service_replacement_rule(service, selected, result)))]
pub fn retirement_service_replacement<'a>(
    service: &str,
    selected: Option<(&str, &'a str)>,
) -> Option<&'a str> {
    match selected {
        Some((selected_service, connection)) if service == selected_service => Some(connection),
        _ => None,
    }
}

// Rule — Retain every original service byte and its exact byte length for digest framing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_scope_entry_rule(service, result)))]
pub fn retirement_scope_entry(service: &[u8]) -> (u64, &[u8]) {
    (service.len() as u64, service)
}

// Rule — Release the original owner for the baseline read only when recovery is available.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_owner_for_baseline_rule(available, owner, result)))]
pub fn retirement_owner_for_baseline<T>(available: bool, owner: T) -> Option<T> {
    if available {
        Some(owner)
    } else {
        None
    }
}

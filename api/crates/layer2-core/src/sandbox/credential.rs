use cma_sandbox_domain::sandbox_credential_state::{
    sandbox_credential_state, CredentialState, InitialCredentialScope,
};
use cma_sandbox_domain::sandbox_credential_validation::{
    sandbox_credential_accepts, sandbox_credential_source, CredentialSource, RecordedCredential,
};
use serde::{Deserialize, Serialize};

use crate::ids::{ServiceId, SubjectId};

/// Who owns credential rotation and provider revocation. Supplied values are
/// delivered from encrypted custody; their issuer retains those responsibilities.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SandboxCredentialSource {
    #[default]
    Managed,
    ManagedConnection {
        initial: InitialServiceConnection,
    },
    Provided {
        key_sha256: String,
    },
    /// Stable supplied-key authority; each custody generation pins its own hash.
    Binding {
        binding_id: String,
        /// The immutable destination allowed to receive this supplied credential.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_endpoint: Option<String>,
    },
}

impl SandboxCredentialSource {
    pub fn is_managed(&self) -> bool {
        matches!(self, Self::Managed | Self::ManagedConnection { .. })
    }

    pub fn is_default_managed(&self) -> bool {
        matches!(self, Self::Managed)
    }

    pub fn initial_connection(&self) -> Option<&InitialServiceConnection> {
        match self {
            Self::ManagedConnection { initial } => Some(initial),
            _ => None,
        }
    }

    // formal: open — Carry the recorded credential source and its actual binding identifier check. | Layer 2 credential source variants | Map the stored variant and call valid_binding_id for its original identifier. | sandbox::lifecycle_tests::retained_credential_validation_uses_the_original_connection_and_provider_keys
    pub(super) fn validation_source(&self) -> CredentialSource<'_> {
        match self {
            Self::Managed | Self::ManagedConnection { .. } => CredentialSource::Managed,
            Self::Provided { key_sha256 } => CredentialSource::Provided(key_sha256),
            Self::Binding {
                binding_id,
                tool_endpoint,
            } => CredentialSource::Binding {
                identifier_valid: super::binding::valid_binding_id(binding_id),
                endpoint: tool_endpoint.as_deref(),
            },
        }
    }

    // formal: blocked — Validate the recorded credential source. | cross-crate call | Pass the observed source and original endpoint to cma_sandbox_domain::sandbox_credential_validation::sandbox_credential_source. | sandbox::lifecycle_tests::retained_credential_validation_uses_the_original_connection_and_provider_keys
    pub fn validate(&self) -> bool {
        sandbox_credential_source(self.validation_source())
    }

    pub fn accepts(&self, authority: &SandboxCredentialAuthority) -> bool {
        sandbox_credential_accepts(self.validation_source(), authority.observed())
    }
}

/// Explicit owner authorization added after the immutable creation scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxServiceGrant {
    pub services: Vec<ServiceId>,
    pub authorized_by: SubjectId,
    pub authorized_at: String,
    /// Credentials at or below this reservation predate the expanded scope.
    pub credential_generation_floor: u64,
}

/// An owner-selected connection for one service in a Sandbox scope revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceConnectionSelection {
    pub service: ServiceId,
    pub connection_id: String,
}

impl ServiceConnectionSelection {
    // formal: core — Require the selected service and valid connection identifier. | typed service IDs | Borrow the exact supplied service IDs before the shared domain rule. | cma_sandbox_domain::connection_scope::connection_matches_scope
    pub fn matches_scope(&self, services: &[ServiceId]) -> bool {
        let names = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
        cma_sandbox_domain::connection_scope::connection_matches_scope(
            self.service.as_str(),
            self.connection_id.as_bytes(),
            &names,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialServiceConnection {
    pub selection: ServiceConnectionSelection,
    pub requirement: RepositoryCredentialRequirement,
    pub repository: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepositoryCredentialRequirement {
    PublicRepositoryWrite,
    PrivateRepositoryRead,
}

/// The latest exact owner-approved scope, separate from immutable creation scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxServiceScopeRevision {
    pub revision: u64,
    pub services: Vec<ServiceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<ServiceConnectionSelection>,
    pub authorized_by: SubjectId,
    pub authorized_at: String,
    /// Credentials at or below this reservation predate this exact scope.
    pub credential_generation_floor: u64,
    /// Runtime whose original startup environment is retained during this revision.
    pub runtime: super::RuntimeBinding,
    /// Startup service names are immutable for an existing runtime even while its key rotates.
    pub runtime_services: Vec<ServiceId>,
}

/// Non-secret evidence for one sandbox credential. For supplied credentials the
/// key id is a hash receipt, state version is one and expiry is unknown (empty).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCredentialAuthority {
    pub generation: u64,
    pub provider_key_id: String,
    pub provider_state_version: i64,
    pub issued_at: String,
    pub expires_at: String,
    pub grant_fingerprint: String,
}

impl SandboxCredentialAuthority {
    // formal: no decision — Borrow the original authority fields without converting their values.
    fn observed(&self) -> RecordedCredential<'_> {
        RecordedCredential {
            generation: self.generation,
            provider_key: &self.provider_key_id,
            provider_version: self.provider_state_version,
            expiry: &self.expires_at,
            grant_fingerprint: &self.grant_fingerprint,
        }
    }
}

/// A provider key which must remain visible until revocation succeeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRevokeDebt {
    pub provider_key_id: String,
    pub queued_at: String,
}

/// Provider sign-in state for profiles that use the owner's own model account.
/// CMA records only the state; credential bytes stay inside the sandbox home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxSignInState {
    NotRequired,
    Required,
    Complete,
}

/// The accepted subscription command, for attribution to its caller. Never stored or serialized.
#[derive(Clone, Copy, Debug)]
pub enum SubscriptionDecision {
    Start,
    Reconnect,
    Cancel,
    Launch,
}

/// Durable, non-secret sandbox credential custody metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCredentialState {
    #[serde(
        default,
        skip_serializing_if = "SandboxCredentialSource::is_default_managed"
    )]
    pub source: SandboxCredentialSource,
    #[serde(default)]
    pub reaches: Vec<ServiceId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_grants: Vec<SandboxServiceGrant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_scope: Option<SandboxServiceScopeRevision>,
    /// Highest custody generation reserved for this sandbox.
    pub key_generation: u64,
    pub delivered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<SandboxCredentialAuthority>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<SandboxCredentialAuthority>,
    #[serde(default)]
    pub revoke_debt: Vec<SandboxRevokeDebt>,
    pub sign_in: SandboxSignInState,
}

impl SandboxCredentialState {
    // formal: no decision — Forward the installed connection and the original initial fallback to cma_sandbox_domain::credential_scope::selected_scope_connection. | Credential projections | Native case sandbox::credential::tests::retained_access_uses_the_installed_scope_or_original_fallbacks
    pub fn selected_connection(&self) -> Option<&ServiceConnectionSelection> {
        cma_sandbox_domain::credential_scope::selected_scope_connection(
            self.service_scope
                .as_ref()
                .map(|scope| scope.connection.as_ref()),
            |()| self.source.initial_connection().map(|initial| &initial.selection),
        )
    }

    pub fn selected_repository_connection(&self) -> Option<&InitialServiceConnection> {
        let initial = self.source.initial_connection()?;
        (self.selected_connection() == Some(&initial.selection)).then_some(initial)
    }

    // formal: no decision — Forward the installed floor and the last grant's floor to cma_sandbox_domain::credential_scope::scope_generation_floor. | Credential projections | Native case sandbox::credential::tests::retained_access_uses_the_installed_scope_or_original_fallbacks
    pub fn service_access_generation_floor(&self) -> u64 {
        cma_sandbox_domain::credential_scope::scope_generation_floor(
            self.service_scope
                .as_ref()
                .map(|scope| scope.credential_generation_floor),
            |()| {
                self.service_grants
                    .last()
                    .map(|grant| grant.credential_generation_floor)
            },
        )
    }

    // formal: no decision — Forward the stored revision to cma_sandbox_domain::credential_reaches::effective_reach_source and the immutable base and all grant services to cma_sandbox_domain::credential_reaches::canonical_reach_union, then return the selected services.
    pub fn effective_reaches(&self) -> Vec<ServiceId> {
        use cma_sandbox_domain::credential_reaches::{
            canonical_reach_union, effective_reach_source, EffectiveReachSource,
        };

        let scope = self.service_scope.as_ref().map(|scope| scope.services.as_slice());
        match effective_reach_source(scope) {
            EffectiveReachSource::Scope(services) => services.to_vec(),
            EffectiveReachSource::CanonicalUnion => {
                let entries = self
                    .reaches
                    .iter()
                    .chain(self.service_grants.iter().flat_map(|grant| &grant.services))
                    .map(|service| (service.as_str(), ()))
                    .collect();
                canonical_reach_union(entries)
                    .into_iter()
                    .map(ServiceId::new)
                    .collect()
            }
        }
    }

    /// Recover the environment originally rendered for this runtime generation.
    /// A replaced process can change its boot identity without changing that environment.
    pub fn runtime_reaches(&self, runtime: &super::RuntimeBinding) -> Vec<ServiceId> {
        if let Some(scope) = self.service_scope.as_ref().filter(|scope| {
            scope.runtime.runtime_id == runtime.runtime_id
                && scope.runtime.runtime_version == runtime.runtime_version
                && scope.runtime.provision_generation == runtime.provision_generation
        }) {
            return scope.runtime_services.clone();
        }
        self.effective_reaches()
    }

    // formal: open — Bind the original service reach and both recorded authorities to the credential check. | Concrete Layer 2 credential and debt records | Pass the actual current and pending authorities, scope and debt rows to cma_sandbox_domain::sandbox_credential_state::sandbox_credential_state. | sandbox::lifecycle_tests::retained_credential_validation_uses_the_original_connection_and_provider_keys
    pub fn validate(&self) -> bool {
        let selection = self
            .source
            .initial_connection()
            .map(|initial| &initial.selection);
        let reaches = selection.map(|_| {
            self.reaches
                .iter()
                .map(ServiceId::as_str)
                .collect::<Vec<_>>()
        });
        let initial = selection
            .zip(reaches.as_deref())
            .map(|(selection, reaches)| InitialCredentialScope {
                service: selection.service.as_str(),
                connection: &selection.connection_id,
                reaches,
            });
        sandbox_credential_state(
            CredentialState {
                source: self.source.validation_source(),
                initial,
                grants: &self.service_grants,
                revision: self.service_scope.as_ref(),
                reserved_generation: self.key_generation,
                current: self
                    .current
                    .as_ref()
                    .map(SandboxCredentialAuthority::observed),
                pending: self
                    .pending
                    .as_ref()
                    .map(SandboxCredentialAuthority::observed),
                delivered: self.delivered,
                debts: &self.revoke_debt,
            },
            |debt| debt.provider_key_id.as_str(),
        )
    }

    pub fn next_generation(&self) -> Option<u64> {
        self.key_generation.checked_add(1)
    }

    pub fn queue_revoke(&mut self, provider_key_id: String, queued_at: String) {
        if !self
            .revoke_debt
            .iter()
            .any(|debt| debt.provider_key_id == provider_key_id)
        {
            self.revoke_debt.push(SandboxRevokeDebt {
                provider_key_id,
                queued_at,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_access_uses_the_installed_scope_or_original_fallbacks() {
        let initial = ServiceConnectionSelection {
            service: ServiceId::new("github"),
            connection_id: "initial".into(),
        };
        let installed = ServiceConnectionSelection {
            service: ServiceId::new("github"),
            connection_id: "installed".into(),
        };
        let owner = SubjectId::new("fixture-owner");
        let at = "2026-01-01T00:00:00Z";
        let mut credential = SandboxCredentialState {
            source: SandboxCredentialSource::ManagedConnection {
                initial: InitialServiceConnection {
                    selection: initial.clone(),
                    requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
                    repository: "fixture/repository".into(),
                },
            },
            reaches: vec![ServiceId::new("github")],
            service_grants: Vec::new(),
            service_scope: None,
            key_generation: 9,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: Vec::new(),
            sign_in: SandboxSignInState::NotRequired,
        };
        assert_eq!(credential.selected_connection(), Some(&initial));
        assert_eq!(credential.service_access_generation_floor(), 0);

        credential.service_grants = [7, 5]
            .map(|floor| SandboxServiceGrant {
                services: vec![ServiceId::new("other-service")],
                authorized_by: owner.clone(),
                authorized_at: at.into(),
                credential_generation_floor: floor,
            })
            .to_vec();
        assert_eq!(credential.service_access_generation_floor(), 5);
        assert_eq!(credential.selected_connection(), Some(&initial));

        credential.service_scope = Some(SandboxServiceScopeRevision {
            revision: 1,
            services: vec![ServiceId::new("github")],
            connection: Some(installed.clone()),
            authorized_by: owner,
            authorized_at: at.into(),
            credential_generation_floor: 0,
            runtime: super::super::RuntimeBinding {
                boot_id: Some("fixture-boot".into()),
                runtime_id: "fixture-runtime".into(),
                runtime_version: "fixture-version".into(),
                provision_generation: Some(7),
                bound_at: at.into(),
            },
            runtime_services: vec![ServiceId::new("github")],
        });
        assert_eq!(credential.selected_connection(), Some(&installed));
        assert_eq!(credential.service_access_generation_floor(), 0);
        let scope = credential.service_scope.as_mut().unwrap();
        scope.connection = None;
        scope.credential_generation_floor = 8;
        assert_eq!(credential.selected_connection(), None);
        assert_eq!(credential.service_access_generation_floor(), 8);

        credential.service_scope = None;
        credential.source = SandboxCredentialSource::Managed;
        assert_eq!(credential.selected_connection(), None);
        assert_eq!(credential.service_access_generation_floor(), 5);
    }
}

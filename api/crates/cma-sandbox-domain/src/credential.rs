use serde::{Deserialize, Serialize};

use crate::binding::{
    endpoint::valid_tool_endpoint,
    validation::{valid_id, valid_sha256},
};
use crate::runtime_binding::RuntimeBinding;
use cma_types::{ServiceId, SubjectId};

pub use crate::RepositoryCredentialRequirement;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("credential_spec.rs");
#[cfg(verus_keep_ghost)]
include!("credential_state_exports_spec.rs");

mod revocation_debt;
pub use revocation_debt::append_revocation_debt;

mod service_access_floor;
pub use service_access_floor::{credential_generation_successor, service_access_floor};

pub mod service_reaches;

pub(crate) mod service_access_successor;
pub use service_access_successor::{
    same_credential_receipt, same_credential_source, same_credential_state, same_service_grant,
    same_service_ids, service_access_successor_allowed, service_scope_preserved,
};

/// Who owns credential rotation and provider revocation. Supplied values are
/// delivered from encrypted custody; their issuer retains those responsibilities.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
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
        #[cfg_attr(
            not(verus_keep_ghost),
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        tool_endpoint: Option<String>,
    },
}

impl SandboxCredentialSource {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_managed_rule(self, result)))]
    pub fn is_managed(&self) -> bool {
        matches!(self, Self::Managed | Self::ManagedConnection { .. })
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_default_managed_rule(self, result)))]
    pub fn is_default_managed(&self) -> bool {
        matches!(self, Self::Managed)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_initial_connection_rule(self, result)))]
    pub fn initial_connection(&self) -> Option<&InitialServiceConnection> {
        match self {
            Self::ManagedConnection { initial } => Some(initial),
            _ => None,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_source_rule(self, result)))]
    pub fn validate(&self) -> bool {
        match self {
            Self::Managed | Self::ManagedConnection { .. } => true,
            Self::Binding { binding_id, tool_endpoint } => {
                valid_id(binding_id.as_str(), 1)
                    && match tool_endpoint {
                        None => true,
                        Some(endpoint) => valid_tool_endpoint(endpoint.as_str()),
                    }
            }
            Self::Provided { key_sha256 } => valid_sha256(key_sha256.as_str()),
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_receipt_rule(self, authority, result)))]
    pub fn accepts(&self, authority: &SandboxCredentialAuthority) -> bool {
        if self.is_managed() {
            return !authority.expires_at.is_empty();
        }
        if !self.validate() || authority.provider_state_version != 1 || !authority.expires_at.is_empty() {
            return false;
        }
        let receipt = authority.provider_key_id.as_str().as_bytes();
        let prefix = "provided-".as_bytes();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_strlit("provided-");
            vstd::string::is_ascii_spec_bytes("provided-");
        }
        if receipt.len() != 73 {
            return false;
        }
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= 73, receipt.len() == 73, prefix.len() == 9,
                receipt@ == vstd::utf8::encode_utf8(authority.provider_key_id@),
                prefix@ == vstd::utf8::encode_utf8("provided-"@),
                !credential_managed_rule(self, true),
                credential_source_rule(self, true),
                authority.provider_state_version == 1, authority.expires_at@.len() == 0,
                forall |i: int| 0 <= i < index ==> receipt_byte(self, i, #[trigger] receipt@[i]),
            decreases 73 - index,
        ))]
        while index < 73 {
            let byte = receipt[index];
            if index < 9 {
                if byte != prefix[index] {
                    return false;
                }
            } else if let Self::Provided { key_sha256 } = self {
                if byte != key_sha256.as_str().as_bytes()[index - 9] {
                    return false;
                }
            } else if !byte.is_ascii_digit() && !matches!(byte, b'a'..=b'f') {
                return false;
            }
            index += 1;
        }
        true
    }
}

/// Explicit owner authorization added after the immutable creation scope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxServiceGrant {
    pub services: Vec<ServiceId>,
    pub authorized_by: SubjectId,
    pub authorized_at: String,
    /// Credentials at or below this reservation predate the expanded scope.
    pub credential_generation_floor: u64,
}

impl PartialEq for SandboxServiceGrant {
    // formal: core — Compare the exact retained grant and ordered services. | credential::service_access_successor::same_service_grant
    fn eq(&self, other: &Self) -> bool {
        same_service_grant(self, other)
    }
}

pub use crate::credential_records::ServiceConnectionSelection;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct InitialServiceConnection {
    pub selection: ServiceConnectionSelection,
    pub requirement: RepositoryCredentialRequirement,
    pub repository: String,
}

/// The latest exact owner-approved scope, separate from immutable creation scope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxServiceScopeRevision {
    pub revision: u64,
    pub services: Vec<ServiceId>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub connection: Option<ServiceConnectionSelection>,
    pub authorized_by: SubjectId,
    pub authorized_at: String,
    /// Credentials at or below this reservation predate this exact scope.
    pub credential_generation_floor: u64,
    /// Runtime whose original startup environment is retained during this revision.
    pub runtime: RuntimeBinding,
    /// Startup service names are immutable for an existing runtime even while its key rotates.
    pub runtime_services: Vec<ServiceId>,
}

impl PartialEq for SandboxServiceScopeRevision {
    // formal: core — Compare the exact retained scope and its runtime and connection. | credential::service_access_successor::service_scope_preserved
    fn eq(&self, other: &Self) -> bool {
        service_scope_preserved(Some(self), Some(other))
    }
}

pub use crate::credential_records::SandboxCredentialAuthority;

/// A provider key which must remain visible until revocation succeeds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxRevokeDebt {
    pub provider_key_id: String,
    pub queued_at: String,
}

/// Provider sign-in state for profiles that use the owner's own model account.
/// CMA records only the state; credential bytes stay inside the sandbox home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SandboxSignInState {
    NotRequired,
    Required,
    Complete,
}

/// Durable, non-secret sandbox credential custody metadata.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxCredentialState {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(
            default,
            skip_serializing_if = "SandboxCredentialSource::is_default_managed"
        )
    )]
    pub source: SandboxCredentialSource,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub reaches: Vec<ServiceId>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub service_grants: Vec<SandboxServiceGrant>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub service_scope: Option<SandboxServiceScopeRevision>,
    /// Highest custody generation reserved for this sandbox.
    pub key_generation: u64,
    pub delivered: bool,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub current: Option<SandboxCredentialAuthority>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub pending: Option<SandboxCredentialAuthority>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub revoke_debt: Vec<SandboxRevokeDebt>,
    pub sign_in: SandboxSignInState,
}

impl PartialEq for SandboxCredentialState {
    // formal: core — Compare the complete retained credential state. | credential::service_access_successor::same_credential_state
    fn eq(&self, other: &Self) -> bool {
        same_credential_state(self, other)
    }
}

impl SandboxCredentialState {
    // formal: open — Prove that an explicit scope takes precedence and which exact reference is returned.
    pub fn selected_connection(&self) -> Option<&ServiceConnectionSelection> {
        match &self.service_scope {
            Some(scope) => scope.connection.as_ref(),
            None => self
                .source
                .initial_connection()
                .map(|initial| &initial.selection),
        }
    }

    // formal: open — Prove the initial-selection equality and exact returned connection.
    pub fn selected_repository_connection(&self) -> Option<&InitialServiceConnection> {
        let initial = self.source.initial_connection()?;
        (self.selected_connection() == Some(&initial.selection)).then_some(initial)
    }

    // formal: core — Pass the observed revision floor and last retained grant floor. | credential::service_access_floor::service_access_floor
    pub fn service_access_generation_floor(&self) -> u64 {
        service_access_floor(
            self.service_scope.as_ref().map(|scope| scope.credential_generation_floor),
            self.service_grants.last().map(|grant| grant.credential_generation_floor),
        )
    }

    // formal: core — Borrow the recorded scope and the original initial and granted services. | credential::service_reaches::resolve_service_reaches
    pub fn effective_reaches(&self) -> Vec<ServiceId> {
        service_reaches::resolve_service_reaches(
            self.service_scope.as_ref().map(|scope| scope.services.as_slice()),
            &self.reaches,
            &self.service_grants,
        )
    }

    /// Recover the environment originally rendered for this runtime generation.
    /// A replaced process can change its boot identity without changing that environment.
    // formal: open — Prove exact runtime incarnation comparison and scope fallback.
    pub fn runtime_reaches(&self, runtime: &RuntimeBinding) -> Vec<ServiceId> {
        if let Some(scope) = self
            .service_scope
            .as_ref()
            .filter(|scope| scope.runtime.same_environment(runtime))
        {
            return scope.runtime_services.clone();
        }
        self.effective_reaches()
    }

    // formal: open — Prove the exact credential-source, generation, delivery, reachability, and retained debt predicates.
    pub fn validate(&self) -> bool {
        let authority_valid = |authority: &SandboxCredentialAuthority| {
            self.source.accepts(authority)
                && authority.generation > 0
                && authority.generation <= self.key_generation
                && !authority.provider_key_id.trim().is_empty()
                && authority.provider_state_version > 0
                && authority.grant_fingerprint.len() == 64
                && authority
                    .grant_fingerprint
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        };
        self.source.validate()
            && self
                .source
                .initial_connection()
                .is_none_or(|initial| initial.selection.matches_scope(&self.reaches))
            && (self.source.is_managed()
                || (self.service_grants.is_empty() && self.service_scope.is_none()))
            && self.current.as_ref().is_none_or(authority_valid)
            && self.pending.as_ref().is_none_or(authority_valid)
            && self.delivered == self.current.is_some()
            && self
                .pending
                .as_ref()
                .is_none_or(|pending| pending.generation == self.key_generation)
            && self.revoke_debt.iter().all(|debt| {
                !debt.provider_key_id.trim().is_empty()
                    && self
                        .current
                        .as_ref()
                        .is_none_or(|current| current.provider_key_id != debt.provider_key_id)
                    && self
                        .pending
                        .as_ref()
                        .is_none_or(|pending| pending.provider_key_id != debt.provider_key_id)
            })
    }

    // formal: core — Pass the original reserved generation to the checked successor. | credential::service_access_floor::credential_generation_successor
    pub fn next_generation(&self) -> Option<u64> {
        credential_generation_successor(self.key_generation)
    }

    // formal: core — Forward the original debt and requested key and timestamp. | credential::revocation_debt::append_revocation_debt
    pub fn queue_revoke(&mut self, provider_key_id: String, queued_at: String) {
        append_revocation_debt(&mut self.revoke_debt, provider_key_id, queued_at);
    }
}

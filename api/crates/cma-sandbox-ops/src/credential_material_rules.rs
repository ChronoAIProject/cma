//! Exact identity of an already admitted Sandbox credential.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_material_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CredentialAuthorityIdentity<'a> {
    pub generation: u64,
    pub provider_key_id: &'a str,
    pub provider_state_version: i64,
    pub issued_at: &'a str,
    pub expires_at: &'a str,
    pub grant_fingerprint: &'a str,
}

// Rule — Credential authorities match only when all six recorded fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures credential_authority_identity_matches_rule(observed, admitted, matched)))]
pub fn credential_authority_identity_matches(
    observed: CredentialAuthorityIdentity<'_>,
    admitted: CredentialAuthorityIdentity<'_>,
) -> bool {
    observed.generation == admitted.generation
        && observed.provider_key_id == admitted.provider_key_id
        && observed.provider_state_version == admitted.provider_state_version
        && observed.issued_at == admitted.issued_at
        && observed.expires_at == admitted.expires_at
        && observed.grant_fingerprint == admitted.grant_fingerprint
}

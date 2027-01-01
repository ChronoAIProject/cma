//! Persisted canary grant state and the exact authority required for consumption.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("canary_grant_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields))]
pub enum CanaryGrantState {
    Issued,
    Revoked,
    Consumed { operation_id: String },
}

/// The five recorded and requested fields that must identify the same grant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CanaryGrantIdentity<'a> {
    pub id: &'a str,
    pub release_key: &'a str,
    pub manifest_digest: &'a str,
    pub descriptor_sha256: &'a str,
    pub policy_revision: i64,
}

/// The actual stored identity, consent and state of a grant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CanaryGrantRecord<'a> {
    pub identity: CanaryGrantIdentity<'a>,
    pub consent_sha256: &'a str,
    pub state: &'a CanaryGrantState,
}

/// Read the existing 64-byte lowercase hexadecimal format without a prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_canary_digest_rule(digest, result)))]
pub fn canonical_canary_digest(digest: &str) -> bool {
    let bytes = digest.as_bytes();
    if bytes.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == digest.spec_bytes(), bytes.len() == 64, index <= 64,
            forall |i: int| 0 <= i < index ==> crate::runtime_pointer::hex_digit(#[trigger] bytes@[i]),
        decreases 64 - index,
    ))]
    while index < 64 {
        let byte = bytes[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures canary_grant_matches_rule(recorded, expected, allowed)))]
pub fn canary_grant_matches(recorded: &CanaryGrantRecord<'_>, expected: &CanaryGrantIdentity<'_>) -> bool {
    recorded.identity.id == expected.id
        && recorded.identity.release_key == expected.release_key
        && recorded.identity.manifest_digest == expected.manifest_digest
        && recorded.identity.descriptor_sha256 == expected.descriptor_sha256
        && canonical_canary_digest(recorded.consent_sha256)
        && recorded.identity.policy_revision == expected.policy_revision
        && matches!(recorded.state, CanaryGrantState::Issued)
}

/// Request fields stored with issuance, including the exact BSON expiry in milliseconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CanaryGrantIssuance<'a> {
    pub release_key: &'a str,
    pub policy_revision: i64,
    pub consent_sha256: &'a str,
    pub expires_at_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures canary_revision_successor_rule(revision, next)))]
pub fn canary_revision_successor(revision: i64) -> Option<i64> {
    revision.checked_add(1)
}

/// Recover the issued revision of the exact request, even after consumption or revocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures canary_issuance_revision_rule(stored, stored_revision, state, requested, expected_revision, result),
))]
pub fn canary_issuance_revision(
    stored: &CanaryGrantIssuance<'_>,
    stored_revision: i64,
    state: &CanaryGrantState,
    requested: &CanaryGrantIssuance<'_>,
    expected_revision: i64,
) -> Option<i64> {
    let revision = match state {
        CanaryGrantState::Issued => stored_revision,
        _ => stored_revision.checked_sub(1)?,
    };
    if revision == canary_revision_successor(expected_revision)?
        && stored.release_key == requested.release_key
        && stored.policy_revision == requested.policy_revision
        && stored.consent_sha256 == requested.consent_sha256
        && stored.expires_at_ms == requested.expires_at_ms
    {
        Some(revision)
    } else {
        None
    }
}

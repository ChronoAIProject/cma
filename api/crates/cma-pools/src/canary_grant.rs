//! Persisted canary grant state and authority for issuance, consumption and revocation.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("canary_grant_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// Validate a request before opening the issuance transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures canary_issuance_input_rule(expected_revision, consent, valid)))]
pub fn canary_issuance_input(expected_revision: i64, consent: &str) -> bool {
    expected_revision >= 0 && canonical_canary_digest(consent)
}

/// Accept at most one matching receipt across the Agent and Debian Desktop slots.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unique_canary_receipt_rule(agent, desktop, result)))]
pub fn unique_canary_receipt<T>(
    agent: Option<T>,
    desktop: Option<T>,
) -> Result<Option<T>, DuplicateCanaryReceipt> {
    match (agent, desktop) {
        (Some(_), Some(_)) => Err(DuplicateCanaryReceipt),
        (Some(receipt), None) | (None, Some(receipt)) => Ok(Some(receipt)),
        (None, None) => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DuplicateCanaryReceipt;

/// The identity and revision the owner supplied when revoking a grant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CanaryRevocationIdentity<'a> {
    pub grant_id: &'a str,
    pub release_key: &'a str,
    pub revision: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures canary_revocation_matches_rule(stored, state, requested, matches)))]
pub fn canary_revocation_matches(
    stored: &CanaryRevocationIdentity<'_>,
    state: &CanaryGrantState,
    requested: &CanaryRevocationIdentity<'_>,
) -> bool {
    stored.grant_id == requested.grant_id
        && stored.release_key == requested.release_key
        && stored.revision == requested.revision
        && matches!(state, CanaryGrantState::Issued)
}

/// Which grant deadlines the database must check against its own clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanaryExpiryFence {
    NewLive,
    NewLiveAndPreviousElapsed,
    PreviousLive,
    Unconditional,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures canary_expiry_fence_rule(previous, next, fence)))]
pub fn canary_expiry_fence(
    previous: Option<&CanaryGrantState>,
    next: &CanaryGrantState,
) -> CanaryExpiryFence {
    match next {
        CanaryGrantState::Issued => match previous {
            Some(CanaryGrantState::Issued) => CanaryExpiryFence::NewLiveAndPreviousElapsed,
            _ => CanaryExpiryFence::NewLive,
        },
        CanaryGrantState::Consumed { .. } => CanaryExpiryFence::PreviousLive,
        CanaryGrantState::Revoked => CanaryExpiryFence::Unconditional,
    }
}

/// The policy write authorized by the expected revision and both consent scopes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanaryPolicyWrite {
    Initial,
    Advance(i64),
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canary_policy_write_rule(expected, catalog, owner_scope, result)))]
pub fn canary_policy_write(expected: i64, catalog: &str, owner_scope: &str) -> CanaryPolicyWrite {
    if expected < 0 || !canonical_canary_digest(catalog) || !canonical_canary_digest(owner_scope) {
        return CanaryPolicyWrite::Refused;
    }
    if expected == 0 {
        return CanaryPolicyWrite::Initial;
    }
    match canary_revision_successor(expected) {
        Some(revision) => CanaryPolicyWrite::Advance(revision),
        None => CanaryPolicyWrite::Refused,
    }
}

// Store the same tagged representation in native and proof builds.
#[derive(Serialize, Deserialize)]
#[serde(rename = "CanaryGrantState", tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum CanaryGrantStateWire<OperationId> {
    Issued,
    Revoked,
    Consumed { operation_id: OperationId },
}

impl Serialize for CanaryGrantState {
    // formal: blocked — Encode the exact state tag and original operation ID. | Serde serializer | Project each variant into its corresponding wire variant without changing payloads. | canary_slot_preserves_the_original_bson_state
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = match self {
            Self::Issued => CanaryGrantStateWire::Issued,
            Self::Revoked => CanaryGrantStateWire::Revoked,
            Self::Consumed { operation_id } => CanaryGrantStateWire::Consumed {
                operation_id: operation_id.as_str(),
            },
        };
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CanaryGrantState {
    // formal: blocked — Decode the original tagged state. | Serde deserializer | Project each decoded variant and its operation ID directly; propagate the decoder error. | canary_slot_preserves_the_original_bson_state
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match CanaryGrantStateWire::deserialize(deserializer)? {
            CanaryGrantStateWire::Issued => Self::Issued,
            CanaryGrantStateWire::Revoked => Self::Revoked,
            CanaryGrantStateWire::Consumed { operation_id } => Self::Consumed { operation_id },
        })
    }
}

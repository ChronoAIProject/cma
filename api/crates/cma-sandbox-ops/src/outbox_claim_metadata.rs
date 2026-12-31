//! Qualify the original stored claim fields before outbox dispatch.

use crate::outbox_debt_rules::{outbox_claim_metadata, outbox_claim_revision, ClaimShape};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_claim_metadata_spec.rs");

/// A field projected from the original BSON value.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredField<T> {
    Missing,
    Invalid,
    Value(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredClaim<'a> {
    Missing,
    Malformed,
    Document {
        member: Option<&'a str>,
        expires_at_ms: Option<i64>,
        invalid_metadata: StoredField<bool>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClaimMetadata {
    pub revision: Option<u64>,
    pub valid: bool,
}

// Rule — A stored identity must contain non-whitespace and no Unicode control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures outbox_claim_member_rule(member, valid)))]
pub fn outbox_identity_text_valid(member: &str) -> bool {
    cma_types::nonblank(member)
        && !member.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == claim_control_scalar(scalar)))]
            |scalar: char| scalar <= '\u{1f}' || ('\u{7f}' <= scalar && scalar <= '\u{9f}'),
        )
}

// Rule — Keep the positive original revision and accept a claim only when the entire stored envelope qualifies.
#[cfg_attr(verus_keep_ghost, verus_spec(metadata => ensures stored_claim_metadata_rule(revision_field, claim, metadata)))]
pub fn stored_claim_metadata(
    revision_field: StoredField<i64>,
    claim: StoredClaim<'_>,
) -> ClaimMetadata {
    let revision = outbox_claim_revision(match revision_field {
        StoredField::Value(value) => Some(value),
        _ => None,
    });
    let revision_present = !matches!(revision_field, StoredField::Missing);
    let (shape, member, expiry, marker) = match claim {
        StoredClaim::Missing => (ClaimShape::Missing, false, false, false),
        StoredClaim::Malformed => (ClaimShape::Malformed, false, false, false),
        StoredClaim::Document {
            member,
            expires_at_ms,
            invalid_metadata,
        } => (
            ClaimShape::Document,
            match member {
                Some(member) => outbox_identity_text_valid(member),
                None => false,
            },
            expires_at_ms.is_some(),
            matches!(
                invalid_metadata,
                StoredField::Missing | StoredField::Value(false)
            ),
        ),
    };
    let valid = outbox_claim_metadata(
        shape,
        revision_present,
        revision.is_some(),
        member,
        expiry,
        marker,
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if let StoredClaim::Document { member: raw_member, expires_at_ms, invalid_metadata } = claim {
            assert(optional_claim_member(raw_member, member));
            assert(valid <==> (revision is Some && expires_at_ms is Some
                && member && (invalid_metadata is Missing || invalid_metadata == StoredField::Value(false))));
            assert(exists|candidate: bool| optional_claim_member(raw_member, candidate)
                && (valid <==> (revision is Some && expires_at_ms is Some && candidate
                    && (invalid_metadata is Missing || invalid_metadata == StoredField::Value(false))))) by {
                let candidate = member;
                assert(optional_claim_member(raw_member, candidate));
            };
        }
    }
    ClaimMetadata { revision, valid }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredAttemptsError {
    IntegerRequired,
    Negative,
}

// Rule — Read the exact nonnegative attempt count, distinguishing a negative integer from a missing or invalid value.
#[cfg_attr(verus_keep_ghost, verus_spec(attempts => ensures stored_attempts_rule(field, attempts)))]
pub fn stored_attempts(field: StoredField<i64>) -> Result<u64, StoredAttemptsError> {
    match field {
        StoredField::Value(value) if value >= 0 => Ok(value as u64),
        StoredField::Value(_) => Err(StoredAttemptsError::Negative),
        _ => Err(StoredAttemptsError::IntegerRequired),
    }
}

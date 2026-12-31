//! Decision rules for retained bearer and identity-proxy records.

use cma_types::StoreError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_rules_spec.rs");

/// Bearer record fields after reading their text and clock representations.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BearerCustodyFields<'a> {
    pub issuer_has_text: bool,
    pub issuer_len: usize,
    pub subject_has_text: bool,
    pub subject_len: usize,
    pub credential: &'a [u8],
    pub token: &'a [u8],
    pub expiry: Option<(u64, u32)>,
}

// Rule — Carry the exact text bounds and credential bytes from the same bearer record.
// The byte slices link the observed lengths to their Verus views.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    ensures bearer_field_projection_rule(issuer, subject, credential, token, expiry, fields),
))]
pub fn observe_bearer_fields<'a>(
    issuer: &str,
    subject: &str,
    credential: &'a [u8],
    token: &'a [u8],
    expiry: Option<(u64, u32)>,
) -> BearerCustodyFields<'a> {
    BearerCustodyFields {
        issuer_has_text: cma_types::nonblank(issuer),
        issuer_len: issuer.as_bytes().len(),
        subject_has_text: cma_types::nonblank(subject),
        subject_len: subject.as_bytes().len(),
        credential,
        token,
        expiry,
    }
}

// Rule — Preserve absence or the exact clock observation and refuse an expiry that predates the epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures bearer_clock_observation_rule(observed, result),
))]
pub fn observe_bearer_clock<E>(
    observed: Option<Result<(u64, u32), E>>,
) -> Result<Option<(u64, u32)>, StoreError> {
    match observed {
        None => Ok(None),
        Some(Ok(expiry)) => Ok(Some(expiry)),
        Some(Err(_)) => Err(invalid_bearer()),
    }
}

impl BearerCustodyFields<'_> {
    // Rule — Accept only bounded nonblank identity fields, lowercase hexadecimal credential
    // IDs, header-safe tokens, and an absent or positive whole-second stored expiry.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bearer_fields_rule(self, result)))]
    pub fn validate(&self) -> Result<(), StoreError> {
        if !self.issuer_has_text
            || self.issuer_len > 2048
            || !self.subject_has_text
            || self.subject_len > 256
            || self.credential.len() != 64
            || !self.credential.iter().all(
                #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == lowercase_hex(*byte)))]
                |byte: &u8| -> bool { byte.is_ascii_digit() || matches!(*byte, b'a'..=b'f') },
            )
            || self.token.is_empty()
            || self.token.len() > 64 * 1024
            || !self.token.iter().all(
                #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == bearer_token_byte(*byte)))]
                |byte: &u8| -> bool { *byte > b' ' && *byte != 127 },
            )
            || !crate::rules::bearer_expiry_is_storable(self.expiry)
        {
            return Err(invalid_bearer());
        }
        Ok(())
    }
}

// Rule — Accept the stored identity precisely when every byte matches the recomputed identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_identity_rule(stored, expected, result)))]
pub fn custody_identity_matches(stored: &[u8; 32], expected: &[u8; 32]) -> bool {
    stored == expected
}

// Rule — Check all five original text fields against the retained grant limits before reading the digest.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures proxy_grant_fields_rule(issuer, service, assertion, subject, incarnation, allowed),
))]
pub fn proxy_grant_fields_allow_digest(
    issuer: &str,
    service: &str,
    assertion: &str,
    subject: &str,
    incarnation: &str,
) -> bool {
    crate::rules::proxy_grant_lengths_are_valid(
        issuer.as_bytes().len(),
        service.as_bytes().len(),
        assertion.as_bytes().len(),
        subject.as_bytes().len(),
        incarnation.as_bytes().len(),
    )
}

// Rule — Return the exact shared malformed-record error used for bearer custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures malformed_bearer(result)))]
pub fn invalid_bearer() -> StoreError {
    StoreError::Malformed("API bearer custody identity is invalid".to_string())
}

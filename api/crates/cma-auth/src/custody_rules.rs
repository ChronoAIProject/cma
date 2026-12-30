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
                |byte: &u8| -> bool { is_header_safe_bearer_byte(*byte) },
            )
            || !crate::rules::bearer_expiry_is_storable(self.expiry)
        {
            return Err(invalid_bearer());
        }
        Ok(())
    }
}

// VCHAR is defined by RFC 5234 Appendix B.1 and referenced by RFC 9110 §5.5.
// Rule — A retained bearer byte must be visible US-ASCII.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bearer_token_byte_rule(byte, result)))]
pub fn is_header_safe_bearer_byte(byte: u8) -> bool {
    matches!(byte, b'!'..=b'~')
}

// Rule — Accept the stored identity precisely when every byte matches the recomputed identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_identity_rule(stored, expected, result)))]
pub fn custody_identity_matches(stored: &[u8; 32], expected: &[u8; 32]) -> bool {
    stored == expected
}

// Rule — Return the exact shared malformed-record error used for bearer custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures malformed_bearer(result)))]
pub fn invalid_bearer() -> StoreError {
    StoreError::Malformed("API bearer custody identity is invalid".to_string())
}

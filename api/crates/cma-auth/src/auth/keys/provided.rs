use super::{KeyIssuer, KeyIssuerError, SecretValue};
use crate::bot_key_rules::provided_key_allowed;

impl KeyIssuer {
    /// Accept an externally managed key without minting or inferring its expiry.
    /// The binding management authority authorizes delivery; the provider still
    /// verifies the key's scope when the runtime uses it.
    // formal: core — Retain the original credential only after its prefix and suffix are admitted. | bot_key_rules::provided_key_allowed
    pub fn provided(value: &str) -> Result<SecretValue, KeyIssuerError> {
        if !provided_key_allowed(value.as_bytes()) {
            return Err(KeyIssuerError::UnexpectedAuthority);
        }
        Ok(SecretValue::new(value.into()))
    }
}

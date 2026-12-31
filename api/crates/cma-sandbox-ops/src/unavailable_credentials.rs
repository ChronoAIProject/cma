//! Sandbox credential effects with no provider authentication authority.

use crate::credential_material::{CredentialError, CredentialMaterial};

pub mod rules;

#[derive(Default)]
pub struct UnavailableSandboxCredentials;

impl UnavailableSandboxCredentials {
    // formal: core — Issue the fixed refusal when provider authentication authority is absent | unavailable_credentials::rules::provider_authority_reason
    pub fn refuse<T>(&self) -> Result<T, CredentialError> {
        Err(CredentialError::Security(
            rules::provider_authority_reason().into(),
        ))
    }

    // formal: no decision — Return the fixed empty material response without reading custody.
    pub fn read_material(&self) -> Result<Option<CredentialMaterial>, CredentialError> {
        Ok(None)
    }
}

use super::KeyIssuerError;
pub use crate::rules::valid_provider_key_id;
use crate::rules::{local_key_name_fields, local_key_name_offset, valid_local_key_identifier};

const KEY_NAME_PREFIX: &str = "cma";

// formal: core — Project the exact identifier decision into the existing issuer error. | rules::valid_local_key_identifier
pub(super) fn validate_credential_id(value: &str) -> Result<(), KeyIssuerError> {
    if valid_local_key_identifier(value) {
        Ok(())
    } else {
        Err(KeyIssuerError::InvalidCredentialId)
    }
}

// formal: core — Format the verified original deployment and credential fields. | rules::local_key_name_fields
pub(super) fn key_name(deployment: &str, credential_id: &str) -> Result<String, KeyIssuerError> {
    let (deployment, credential_id) = local_key_name_fields(deployment, credential_id)
        .ok_or(KeyIssuerError::InvalidCredentialId)?;
    Ok(format!("{KEY_NAME_PREFIX}:{deployment}:{credential_id}"))
}

// Also applies rules::valid_local_key_identifier.
// formal: core — Slice at the exact verified deployment boundary and validate the retained identifier. | rules::local_key_name_offset
pub(super) fn credential_of(deployment: &str, name: &str) -> Option<String> {
    let offset = local_key_name_offset(name.as_bytes(), deployment.as_bytes())?;
    let credential_id = name.get(offset..)?;
    validate_credential_id(credential_id)
        .is_ok()
        .then(|| credential_id.to_owned())
}

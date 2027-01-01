//! Qualify the decoded Ornn envelope and the selected material identity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("response_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrnnEnvelopeError {
    ErrorPresent,
    DataMissing,
}

// Rule — An explicit envelope error refuses before missing data. Otherwise preserve the decoded body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ornn_envelope_rule(has_error, data, result)))]
pub fn ornn_envelope<T>(has_error: bool, data: Option<T>) -> Result<T, OrnnEnvelopeError> {
    if has_error {
        return Err(OrnnEnvelopeError::ErrorPresent);
    }
    match data {
        Some(data) => Ok(data),
        None => Err(OrnnEnvelopeError::DataMissing),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrnnMaterialError {
    PublicVisibilityRequired,
    IdentityChanged,
}

// Rule — Shared warm preparation requires explicit public visibility before comparing the original ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ornn_material_authority_rule(public_only, private, expected, actual, result)))]
pub fn ornn_material_authority(
    public_only: bool,
    private: Option<bool>,
    expected: &str,
    actual: &str,
) -> Result<(), OrnnMaterialError> {
    if public_only && private != Some(false) {
        return Err(OrnnMaterialError::PublicVisibilityRequired);
    }
    if expected != actual {
        return Err(OrnnMaterialError::IdentityChanged);
    }
    Ok(())
}

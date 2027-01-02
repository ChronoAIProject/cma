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

// Rule — Qualify the observed canonical release. Only a literal request pins the exact version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ornn_response_release_rule(requested, observed, result)))]
pub fn ornn_response_release(requested: Option<&str>, observed: &str) -> bool {
    if !crate::skill_rules::skill_release(observed.as_bytes()) {
        return false;
    }
    match requested {
        Some(requested) if crate::skill_rules::skill_release(requested.as_bytes()) => requested == observed,
        _ => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrnnReplyFieldsError {
    Release,
    Name,
    Digest,
}

// Rule — Qualify original response fields in version, name and digest order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ornn_reply_fields_rule(requested, version, name, digest, result)))]
pub fn ornn_reply_fields(
    requested: Option<&str>,
    version: &str,
    name: &str,
    digest: &str,
) -> Result<(), OrnnReplyFieldsError> {
    if !ornn_response_release(requested, version) {
        return Err(OrnnReplyFieldsError::Release);
    }
    if !crate::skill_rules::skill_name(name) {
        return Err(OrnnReplyFieldsError::Name);
    }
    if !crate::rules::history_digest_valid(digest.as_bytes()) {
        return Err(OrnnReplyFieldsError::Digest);
    }
    Ok(())
}

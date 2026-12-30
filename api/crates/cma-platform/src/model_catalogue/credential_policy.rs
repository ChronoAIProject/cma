//! Model catalogue service selection and credential expiry.

use std::time::{Duration, SystemTime};

use cma_types::{seconds_from_rfc3339, ServiceId};

use crate::rules::{
    catalogue_credential_expiry_decision, catalogue_scope, CatalogueExpiryDecision,
    CatalogueService,
};

// formal: core — Observe the two service memberships through the ServiceId interface and render the selected provider name. | rules::catalogue_scope
pub fn catalogue_service(reaches: &[ServiceId]) -> Option<&'static str> {
    let has_public = reaches
        .iter()
        .any(|service| service.as_str() == "chrono-llm-public");
    let has_legacy = !has_public
        && reaches
            .iter()
            .any(|service| service.as_str() == "chrono-llm");
    match catalogue_scope(has_public, has_legacy) {
        Some(CatalogueService::Public) => Some("chrono-llm-public"),
        Some(CatalogueService::Legacy) => Some("chrono-llm"),
        None => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CatalogueExpiryError {
    InvalidEvidence,
    Expired,
}

// formal: core — Decode RFC3339 and SystemTime observations for the verified credential expiry decision. | rules::catalogue_credential_expiry_decision
pub fn catalogue_credential_expiry(
    managed: bool,
    expires_at: Option<&str>,
    now: fn() -> SystemTime,
) -> Result<Option<SystemTime>, CatalogueExpiryError> {
    let expiry = if managed {
        expires_at
            .and_then(seconds_from_rfc3339)
            .and_then(|seconds| {
                SystemTime::UNIX_EPOCH
                    .checked_add(Duration::from_secs(seconds))
                    .map(|expiry| (seconds, expiry))
            })
    } else {
        None
    };
    let observation = expiry.as_ref().map(|(seconds, _)| {
        let now_seconds = now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .map(|elapsed| elapsed.as_secs());
        (*seconds, now_seconds)
    });
    match catalogue_credential_expiry_decision(managed, observation) {
        CatalogueExpiryDecision::Unmanaged => Ok(None),
        CatalogueExpiryDecision::InvalidEvidence => Err(CatalogueExpiryError::InvalidEvidence),
        CatalogueExpiryDecision::Expired => Err(CatalogueExpiryError::Expired),
        CatalogueExpiryDecision::Current => Ok(expiry.map(|(_, expiry)| expiry)),
    }
}

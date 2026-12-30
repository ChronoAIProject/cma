//! Model catalogue service selection and credential expiry.

use std::time::{Duration, SystemTime};

use layer2_core::{seconds_from_rfc3339, ServiceId};

pub fn catalogue_service(reaches: &[ServiceId]) -> Option<&'static str> {
    ["chrono-llm-public", "chrono-llm"]
        .into_iter()
        .find(|name| reaches.iter().any(|service| service.as_str() == *name))
}

#[derive(Debug, PartialEq, Eq)]
pub enum CatalogueExpiryError {
    InvalidEvidence,
    Expired,
}

pub fn catalogue_credential_expiry(
    managed: bool,
    expires_at: Option<&str>,
    now: fn() -> SystemTime,
) -> Result<Option<SystemTime>, CatalogueExpiryError> {
    if !managed {
        return Ok(None);
    }
    let expiry = expires_at
        .and_then(seconds_from_rfc3339)
        .and_then(|expiry| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(expiry)))
        .ok_or(CatalogueExpiryError::InvalidEvidence)?;
    if now() >= expiry {
        return Err(CatalogueExpiryError::Expired);
    }
    Ok(Some(expiry))
}

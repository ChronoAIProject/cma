use std::time::{Duration, SystemTime};

use layer2_core::sandbox::Sandbox;
use layer2_core::seconds_from_rfc3339;

use super::credential_rules;

// The same policy feeds worker scheduling and the store's admission query.
pub const CREDENTIAL_ROTATION_AGE: Duration = Duration::from_secs(12 * 60 * 60);
pub const CREDENTIAL_EXPIRY_MARGIN: Duration = Duration::from_secs(5 * 60);

// formal: core — Project legacy credential source and parsed expiry into the exact delivery timing policy | worker::credential_rules::managed_delivery_valid
pub fn credential_valid_for_delivery(sandbox: &Sandbox, now: SystemTime) -> bool {
    if !sandbox.credential.source.is_managed() {
        return sandbox
            .credential
            .pending
            .as_ref()
            .is_some_and(|pending| sandbox.credential.source.accepts(pending));
    }
    let now = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    credential_rules::managed_delivery_valid(
        now,
        sandbox
            .credential
            .pending
            .as_ref()
            .and_then(|pending| seconds_from_rfc3339(&pending.expires_at)),
        CREDENTIAL_EXPIRY_MARGIN.as_secs(),
    )
}

// formal: core — Parse the exact retained issuance and expiry clocks and reassemble the resulting due time | worker::credential_rules::credential_rotation_due
pub fn credential_rotation_at(sandbox: &Sandbox) -> Option<SystemTime> {
    if !sandbox.credential.source.is_managed() {
        return None;
    }
    let current = sandbox.credential.current.as_ref()?;
    let issued = seconds_from_rfc3339(&current.issued_at)?;
    let expires = seconds_from_rfc3339(&current.expires_at)?;
    let due = credential_rules::credential_rotation_due(
        issued,
        expires,
        CREDENTIAL_ROTATION_AGE.as_secs(),
        CREDENTIAL_EXPIRY_MARGIN.as_secs(),
    )?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(due))
}

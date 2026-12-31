//! Progress and result rules for an Active credential delivery page.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_delivery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialDeliveryError {
    Conflict,
    Other,
}

// Rule — Advance to the last Sandbox only for a nonempty page whose length equals the requested limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_delivery_page_full_rule(rows, limit, result)))]
pub fn credential_delivery_page_full(rows: usize, limit: u16) -> bool {
    rows > 0 && rows == usize::from(limit)
}

// Rule — Only a completed credential delivery contributes to the count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_delivery_count_rule(delivered, result)))]
pub fn credential_delivery_count(delivered: bool) -> usize {
    if delivered {
        1
    } else {
        0
    }
}

// Rule — Keep the first failure other than an ordinary store conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remember_credential_delivery_error_rule(error, saw_error, result)))]
pub fn remember_credential_delivery_error(error: CredentialDeliveryError, saw_error: bool) -> bool {
    !saw_error && matches!(error, CredentialDeliveryError::Other)
}

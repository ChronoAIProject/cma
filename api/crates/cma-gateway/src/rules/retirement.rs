//! Validate the retained identity and state of a retirement receipt.
use crate::response_rules::matches_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_spec.rs");

// Rule — A record without a retirement receipt is ordinary only when it has no history seal.
#[allow(clippy::result_unit_err)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unsealed_record_rule(has_history_seal, result)))]
pub fn ordinary_without_receipt(has_history_seal: bool) -> Result<(), ()> {
    if has_history_seal {
        Err(())
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementIdentity<'a> {
    pub version: u16,
    pub allocation: &'a str,
    pub history_allocation: &'a str,
    pub sandbox: &'a str,
    pub history_sandbox: &'a str,
    pub created_at: &'a str,
    pub history_created_at: &'a str,
}

// Rule — A version-one receipt binds its history to the exact allocation, Sandbox and creation time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_identity_rule(identity, result)))]
pub fn retirement_identity_matches(identity: RetirementIdentity<'_>) -> bool {
    identity.version == 1
        && identity.history_allocation == identity.allocation
        && identity.history_sandbox == identity.sandbox
        && identity.history_created_at == identity.created_at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetiredState<'a> {
    pub status: Option<&'a str>,
    pub record_retired_at: Option<&'a str>,
    pub receipt_retired_at: &'a str,
    pub sealed_at: &'a str,
    pub purge_scheduled: bool,
    pub runtime_attached: bool,
    pub home_attached: bool,
    pub work_step: Option<&'a str>,
    pub work_lease_present: bool,
    pub credential_current: bool,
    pub credential_pending: bool,
    pub has_revoke_debt: bool,
}

// Rule — A sealed Sandbox has the exact retained retirement time and carries no active work or custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_state_rule(state, result)))]
pub fn retirement_state_matches(state: RetiredState<'_>) -> bool {
    matches_text(state.status, "retired")
        && matches_text(state.record_retired_at, state.receipt_retired_at)
        && state.sealed_at == state.receipt_retired_at
        && !state.purge_scheduled
        && !state.runtime_attached
        && !state.home_attached
        && matches_text(state.work_step, "none")
        && !state.work_lease_present
        && !state.credential_current
        && !state.credential_pending
        && !state.has_revoke_debt
}

// Rule — The legacy receipt's provider, state and storage digests are lowercase 64-byte hexadecimal strings.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_digest_rule(digest.spec_bytes(), result)))]
pub fn lowercase_digest(digest: &str) -> bool {
    let bytes = digest.as_bytes();
    bytes.len() == 64 && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == digest_byte(*byte)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    )
}

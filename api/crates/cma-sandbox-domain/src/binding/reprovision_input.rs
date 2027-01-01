use cma_types::{seconds_from_rfc3339, CoreError};

use super::super::{authority_rules, validation};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reprovision_input_spec.rs");
#[cfg(verus_keep_ghost)]
include!("reprovision_intent_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const INVALID_PREPARATION_PROOF: &str = "invalid binding preparation proof";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const PREPARATION_AUTHORITY_CHANGED: &str =
    "binding preparation authority changed or is not terminal";

/// The original fields that determine whether a retained preparation is usable.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparationIntentInput<'a> {
    pub version: u8,
    pub admission_id: &'a str,
    pub target_id: &'a str,
    pub binding_id: &'a str,
    pub owner: &'a str,
    pub manager: &'a str,
    pub generation: u64,
    pub binding_revision: u64,
    pub request_hash: &'a str,
    pub binding_digest: &'a str,
    pub sandbox_digest: &'a str,
    pub workspace_digest: &'a str,
    pub admitted_at: i64,
    pub expires_at: i64,
}

// Rule — Validate the original preparation fields before testing the inclusive start and exclusive expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preparation_intent_rule(&intent, now, result),
))]
pub fn check_preparation_intent(
    intent: PreparationIntentInput<'_>,
    now: Option<i64>,
) -> Result<(), CoreError> {
    if intent.version != 1
        || !bounded_id(intent.admission_id)
        || !bounded_id(intent.target_id)
        || !validation::valid_id(intent.binding_id, 1)
        || !bounded_id(intent.owner)
        || !bounded_id(intent.manager)
        || intent.generation == 0
        || intent.binding_revision == 0
        || !validation::valid_sha256(intent.request_hash)
        || !validation::valid_sha256(intent.binding_digest)
        || !validation::valid_sha256(intent.sandbox_digest)
        || !validation::valid_sha256(intent.workspace_digest)
        || !authority_rules::binding_preparation_window_valid(intent.admitted_at, intent.expires_at)
    {
        return Err(CoreError::InvalidRequest(
            INVALID_PREPARATION_PROOF.to_owned(),
        ));
    }
    if let Some(now) = now {
        if !authority_rules::binding_preparation_is_current(
            intent.admitted_at,
            intent.expires_at,
            now,
        ) {
            return Err(CoreError::InvalidState(
                PREPARATION_AUTHORITY_CHANGED.to_owned(),
            ));
        }
    }
    Ok(())
}

/// Preparation identifiers use 1 to 512 ASCII key bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures preparation_id_rule(value, accepted),
))]
pub fn bounded_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=512).contains(&bytes.len())
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool =>
                ensures allowed == preparation_id_byte(*byte),
            ))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-' | b':' | b'.'),
        )
}

/// Read the original whole UTC seconds as a signed preparation stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preparation_stamp_rule(at, result),
))]
pub fn unix_seconds(at: &str) -> Option<i64> {
    match seconds_from_rfc3339(at) {
        Some(seconds) => Some(seconds as i64),
        None => None,
    }
}

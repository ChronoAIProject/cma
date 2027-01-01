//! Decisions on the exact observed Hosted provider identity and inventory values.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_identity_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderIdentityRef<'a> {
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub image_sha256: &'a str,
    pub spec_fingerprint: &'a str,
    pub runtime_contract: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_label_matches_rule(observed, expected, result)))]
pub fn provider_labels_match(observed: Option<&str>, expected: Option<&str>) -> bool {
    match (observed, expected) {
        (Some(observed), Some(expected)) => observed == expected,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_scope_matches_rule(sandbox, expected_sandbox, creator, expected_creator, result)))]
pub fn provider_scope_matches(
    sandbox: Option<&str>,
    expected_sandbox: &str,
    creator: Option<&str>,
    expected_creator: Option<&str>,
) -> bool {
    provider_labels_match(sandbox, Some(expected_sandbox))
        && provider_labels_match(creator, expected_creator)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_exact_identity_rule(observed, expected, result)))]
pub fn provider_identities_match(
    observed: &ProviderIdentityRef<'_>,
    expected: &ProviderIdentityRef<'_>,
) -> bool {
    observed.sandbox_id == expected.sandbox_id
        && provider_generations_match(observed.generation, expected.generation)
        && observed.image_sha256 == expected.image_sha256
        && observed.spec_fingerprint == expected.spec_fingerprint
        && observed.runtime_contract == expected.runtime_contract
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_generation_matches_rule(observed, expected, result)))]
pub fn provider_generations_match(observed: u64, expected: u64) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_candidate_count_rule(count, result)))]
pub fn provider_candidate_count_allowed(count: usize) -> bool {
    count <= 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_inventory_distinct_rule(handle_inserted, generation_inserted, result)))]
pub fn provider_inventory_row_unique(
    handle_inserted: bool,
    generation_inserted: Option<bool>,
) -> bool {
    handle_inserted && matches!(generation_inserted, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_lifecycle_bytes_rule(bytes, result)))]
pub fn provider_lifecycle_bytes_allowed(bytes: usize) -> bool {
    bytes <= 128
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_lifecycle_state_scalar_rule(scalar, result)))]
pub fn provider_lifecycle_state_scalar_allowed(scalar: char) -> bool {
    !matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_lifecycle_reason_length_rule(scalars, result)))]
pub fn provider_lifecycle_reason_length_allowed(scalars: usize) -> bool {
    scalars <= 1_024
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_lifecycle_reason_scalar_rule(scalar, result)))]
pub fn provider_lifecycle_reason_scalar_allowed(scalar: char) -> bool {
    match scalar {
        '\n' | '\t' => true,
        '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' => false,
        _ => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_lifecycle_state_rule(trimmed, result)))]
pub fn provider_lifecycle_state_is_unknown(trimmed: &str) -> bool {
    trimmed.is_empty()
}

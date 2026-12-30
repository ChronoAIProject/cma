//! Exact persisted counter rules for Pause and Revive provider readback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredCounter {
    Missing,
    InvalidType,
    Signed(i64),
}

/// Older rows without an attempt represent attempt zero. Generation is required.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures retained_provider_counter_binding(attempt, generation, expected_attempt, expected_generation, accepted)))]
pub fn retained_provider_counters_match(
    attempt: StoredCounter,
    generation: StoredCounter,
    expected_attempt: u32,
    expected_generation: u64,
) -> bool {
    let attempt = match attempt {
        StoredCounter::Missing => 0,
        StoredCounter::Signed(value) if value >= 0 => value as u64,
        _ => return false,
    };
    match generation {
        StoredCounter::Signed(value) if value >= 0 => {
            attempt == expected_attempt as u64 && value as u64 == expected_generation
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PermitAction {
    Suspend,
    Resume,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderPermit<'a> {
    pub operation_id: &'a str,
    pub action: PermitAction,
    pub runtime_id: &'a str,
    pub generation: u64,
    pub controller_uid: &'a str,
    pub resource_version: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedProviderPermit<'a> {
    pub operation_id: &'a str,
    pub action: PermitAction,
    pub runtime_id: &'a str,
    pub generation: Option<u64>,
    pub controller_uid: &'a str,
}

/// Reuse the original permit only for the exact effect and provider identity.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures provider_permit_binding(permit, expected, accepted)))]
pub fn provider_permit_matches(
    permit: &ProviderPermit<'_>,
    expected: &ExpectedProviderPermit<'_>,
) -> bool {
    let action_matches = matches!(
        (&permit.action, &expected.action),
        (PermitAction::Suspend, PermitAction::Suspend)
            | (PermitAction::Resume, PermitAction::Resume)
    );
    permit.operation_id == expected.operation_id
        && action_matches
        && permit.runtime_id == expected.runtime_id
        && Some(permit.generation) == expected.generation
        && permit.controller_uid == expected.controller_uid
        && !permit.resource_version.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RevivePublication<'a> {
    pub payload: &'a str,
    pub runtime: &'a str,
    pub boot: &'a str,
    pub generation: u64,
    pub image: Option<&'a str>,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedRevivePublication<'a> {
    pub payload: &'a str,
    pub runtime: &'a str,
    pub previous_boot: Option<&'a str>,
    pub generation: u64,
    pub image: &'a str,
    pub home: Option<&'a str>,
}

/// Publication must be for the same retained runtime on a different boot.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures revive_publication_rule(observed, expected, accepted)))]
pub fn revive_publication_matches(
    observed: &RevivePublication<'_>,
    expected: &ExpectedRevivePublication<'_>,
) -> bool {
    let reuses_previous_boot = match expected.previous_boot {
        Some(boot) => observed.boot == boot,
        None => false,
    };
    let image_matches = match observed.image {
        Some(image) => image == expected.image,
        None => false,
    };
    let home_matches = match expected.home {
        Some(home) => observed.home == home,
        None => false,
    };
    observed.payload == expected.payload
        && observed.runtime == expected.runtime
        && !reuses_previous_boot
        && observed.generation == expected.generation
        && image_matches
        && home_matches
}

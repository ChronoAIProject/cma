#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::home_export_job_shape::HomeClaimMode;

#[cfg(verus_keep_ghost)]
include!("home_volume_store_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeScopeDecision {
    Direct,
    Native,
    Foreign,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures home_scope_rule(
    mode, recorded_scope, configured_scope, decision
)))]
pub fn home_scope_decision(
    mode: HomeClaimMode,
    recorded_scope: Option<&str>,
    configured_scope: &str,
) -> HomeScopeDecision {
    if !matches!(mode, HomeClaimMode::LegacySnapshot) {
        return HomeScopeDecision::Native;
    }
    match recorded_scope {
        Some(recorded) if recorded != configured_scope => HomeScopeDecision::Foreign,
        _ => HomeScopeDecision::Direct,
    }
}

// .github/scripts/agent-sandbox-preflight.mjs requires seed format 1 and readyToUse.
#[cfg_attr(verus_keep_ghost, verus_spec(qualified => ensures home_template_rule(
    recorded_uid, observed_uid, deleting, seed_format, ready, qualified
)))]
pub fn home_template_qualified(
    recorded_uid: &str,
    observed_uid: Option<&str>,
    deleting: bool,
    seed_format: Option<&str>,
    ready: Option<bool>,
) -> bool {
    observed_uid == Some(recorded_uid)
        && !deleting
        && seed_format == Some("1")
        && ready == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeAllocationObservation<T> {
    Absent,
    Present(T),
    Conflicting,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures home_allocation_observation_rule(
    ordinary, adopted, selected
)))]
pub fn home_allocation_observation<T>(
    ordinary: Option<T>,
    adopted: Option<T>,
) -> HomeAllocationObservation<T> {
    match (ordinary, adopted) {
        (Some(_), Some(_)) => HomeAllocationObservation::Conflicting,
        (Some(value), None) | (None, Some(value)) => HomeAllocationObservation::Present(value),
        (None, None) => HomeAllocationObservation::Absent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeClaimRelease<'a> {
    MissingVersion,
    Observe,
    Delete { version: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_claim_release_rule(
    version, deleting, result
)))]
pub fn home_claim_release(
    version: Option<&str>,
    deleting: bool,
) -> HomeClaimRelease<'_> {
    let Some(version) = version else {
        return HomeClaimRelease::MissingVersion;
    };
    if version.is_empty() {
        return HomeClaimRelease::MissingVersion;
    }
    if deleting {
        HomeClaimRelease::Observe
    } else {
        HomeClaimRelease::Delete { version }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(rejected => ensures home_provider_status_rule(status, rejected)))]
pub fn home_provider_rejection_status(status: Option<u16>) -> Option<u16> {
    match status {
        Some(code @ (400 | 401 | 403 | 422)) => Some(code),
        _ => None,
    }
}

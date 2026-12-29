//! Decisions over observed readiness facts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("health_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CHECK_AGE_SECONDS: u64 = 5;

// Rule — Optional workers do not hold readiness. Required workers must be running.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures worker_availability_rule(required, state, available)))]
pub fn worker_is_available(required: bool, state: &str) -> bool {
    !required || state == "running"
}

// Rule — An observed startup age below five seconds allows the startup grace period.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures startup_grace_rule(age_ns, allowed)))]
pub fn within_startup_grace(age_ns: u128) -> bool {
    age_ns < MAX_CHECK_AGE_SECONDS as u128 * 1_000_000_000
}

// Rule — A missing observation is pending. At five seconds its age takes precedence over the probe result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dependency_rule(age_ns, failure, result)))]
pub fn dependency_failure(
    age_ns: Option<u128>,
    failure: Option<&'static str>,
) -> Option<&'static str> {
    match age_ns {
        None => Some("pending"),
        Some(age) if age >= MAX_CHECK_AGE_SECONDS as u128 * 1_000_000_000 => Some("stale"),
        Some(_) => failure,
    }
}

// Rule — Dependency failure takes precedence over unavailable required workers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_rule(dependency_failure, execution_available, result)))]
pub fn readiness_failure(
    dependency_failure: bool,
    execution_available: bool,
) -> Option<&'static str> {
    if dependency_failure {
        Some("store")
    } else if !execution_available {
        Some("workers")
    } else {
        None
    }
}

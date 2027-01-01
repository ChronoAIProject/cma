//! Bound a native provider deadline and preserve an existing funded runtime fence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("funding_policy_spec.rs");

/// Keep at most the existing five-and-a-half-minute provider coverage window.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FUNDING_WINDOW_SECONDS: u64 = 330;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_window_rule(now, until, result)))]
pub fn funding_window(now: u64, until: u64) -> bool {
    until > now && until - now <= MAX_FUNDING_WINDOW_SECONDS
}

// Kubernetes Sandbox Retain preserves the Sandbox and its PVC after shut down.
// https://github.com/kubernetes-sigs/agent-sandbox/blob/main/api/v1beta1/sandbox_types.go
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETAIN_HOME: &str = "Retain";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_retains_home_rule(policy, result)))]
pub fn funding_retains_home(policy: Option<&str>) -> bool {
    matches!(policy, Some(mode) if mode == RETAIN_HOME)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_policy_admission_rule(policy, null, result)))]
pub fn funding_policy_admission(policy: Option<&str>, null: bool) -> bool {
    null || funding_retains_home(policy)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FundingRenewal {
    Expired,
    AlreadyCovered,
    Extend,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_renewal_rule(previous, now, requested, result)))]
pub fn funding_renewal(previous: i64, now: i64, requested: i64) -> FundingRenewal {
    if previous <= now {
        FundingRenewal::Expired
    } else if previous >= requested {
        FundingRenewal::AlreadyCovered
    } else {
        FundingRenewal::Extend
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_confirmation_rule(expected_uid, observed_uid, requested, observed, policy, result)))]
pub fn funding_confirmation(
    expected_uid: Option<&str>,
    observed_uid: Option<&str>,
    requested: &str,
    observed: Option<&str>,
    policy: Option<&str>,
) -> bool {
    let same_uid = match (expected_uid, observed_uid) {
        (None, None) => true,
        (Some(expected), Some(observed)) => expected == observed,
        _ => false,
    };
    same_uid
        && matches!(observed, Some(observed) if observed == requested)
        && funding_retains_home(policy)
}

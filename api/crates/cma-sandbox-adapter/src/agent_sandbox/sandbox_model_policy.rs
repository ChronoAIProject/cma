//! Decide readiness from the observed Sandbox generation and condition rows.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_model_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_spec_digest_rule(actual, expected, result)))]
pub fn sandbox_spec_digest_matches(actual: Option<&str>, expected: Option<&str>) -> bool {
    match (actual, expected) {
        (Some(actual), Some(expected)) => actual == expected,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_sandbox_probe_fields_rule(actual_period, desired_period, actual_timeout_present, desired_timeout, result)))]
pub fn legacy_sandbox_probe_fields(
    actual_period: Option<u64>,
    desired_period: Option<u64>,
    actual_timeout_present: bool,
    desired_timeout: Option<u64>,
) -> Option<(bool, bool)> {
    let period = actual_period == Some(2) && desired_period == Some(1);
    let timeout = !actual_timeout_present && desired_timeout == Some(5);
    if period || timeout {
        Some((period, timeout))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_conditions_ready_rule(generation, conditions@, result)))]
pub fn sandbox_conditions_ready(
    generation: i64,
    conditions: &[(Option<&str>, Option<&str>, Option<i64>)],
) -> bool {
    if generation <= 0 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= conditions@.len(), generation > 0,
            sandbox_nonready_prefix(generation, conditions@, index as int),
        decreases conditions@.len() - index,
    ))]
    while index < conditions.len() {
        let (kind, status, observed_generation) = conditions[index];
        if matches!(kind, Some(kind) if kind == "Ready")
            && matches!(status, Some(status) if status == "True")
            && observed_generation == Some(generation)
        {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_pod_owner_rule(expected, observed, owners@, result)))]
pub fn sandbox_pod_owner_matches(
    expected: (&str, &str, &str, &str, &str),
    observed: (Option<&str>, Option<&str>, Option<&str>),
    owners: &[(&str, &str, &str, &str, Option<bool>)],
) -> bool {
    if !matches!(observed.0, Some(namespace) if namespace == expected.0)
        || !matches!(observed.1, Some(deployment) if deployment == expected.1)
        || !matches!(observed.2, Some(tracking) if tracking == expected.2)
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners@.len(), sandbox_pod_labels_match(expected, observed),
            sandbox_unowned_prefix(expected.3, expected.4, owners@, index as int),
        decreases owners@.len() - index,
    ))]
    while index < owners.len() {
        let (api, kind, name, uid, controller) = owners[index];
        if api == "agents.x-k8s.io/v1beta1"
            && kind == "Sandbox"
            && name == expected.3
            && uid == expected.4
            && controller == Some(true)
        {
            return true;
        }
        index += 1;
    }
    false
}

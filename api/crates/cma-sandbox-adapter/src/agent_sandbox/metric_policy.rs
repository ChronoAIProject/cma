//! Admit only live and attributable infrastructure observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("metric_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_list_allowed_rule(zero_list, result)))]
pub fn metric_list_allowed(zero_list: bool) -> bool {
    !zero_list
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_nonempty_rule(value, result)))]
pub fn metric_nonempty(value: Option<&str>) -> bool {
    matches!(value, Some(value) if !value.is_empty())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_exact_text_rule(observed, expected, result)))]
pub fn metric_exact_text(observed: Option<&str>, expected: &str) -> bool {
    matches!(observed, Some(observed) if observed == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_assignment_rule(sandbox, expected_sandbox, generation, expected_generation, result)))]
pub fn metric_assignment(
    sandbox: Option<&str>,
    expected_sandbox: &str,
    generation: Option<&str>,
    expected_generation: &str,
) -> bool {
    metric_exact_text(sandbox, expected_sandbox)
        && metric_exact_text(generation, expected_generation)
        && expected_generation != "0"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_incarnation_rule(container_id, restart_count, result)))]
pub fn metric_incarnation(container_id: Option<&str>, restart_count: Option<i32>) -> bool {
    metric_nonempty(container_id) && restart_count.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_single_runtime_rule(count, first, result)))]
pub fn metric_single_runtime(count: usize, first: Option<&str>) -> bool {
    count == 1 && metric_exact_text(first, "runtime")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_home_name_rule(name, result)))]
pub fn metric_home_name(name: &str) -> bool {
    name == "home"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_home_volume_rule(name, claim, expected, result)))]
pub fn metric_home_volume(name: &str, claim: Option<&str>, expected: &str) -> bool {
    metric_home_name(name) && metric_exact_text(claim, expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_sandbox_owner_rule(count, kind, api, controller, result)))]
pub fn metric_sandbox_owner(count: usize, kind: &str, api: &str, controller: Option<bool>) -> bool {
    count == 1 && kind == "Sandbox" && api == "agents.x-k8s.io/v1beta1" && controller == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_pvc_scope_rule(namespace, expected_namespace, uid, expected_uid, name, expected_name, result)))]
pub fn metric_pvc_scope(
    namespace: Option<&str>,
    expected_namespace: &str,
    uid: &str,
    expected_uid: &str,
    name: &str,
    expected_name: &str,
) -> bool {
    metric_exact_text(namespace, expected_namespace) && uid == expected_uid && name == expected_name
}

// Binary64 positive finite encodings, from the smallest positive subnormal to
// the value directly below positive infinity (IEEE 754 binary64).
#[cfg_attr(verus_keep_ghost, verus_verify)]
const POSITIVE_INFINITY: u64 = 0x7ff0_0000_0000_0000;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_positive_finite_rule(bits, result)))]
pub fn metric_positive_finite(bits: u64) -> bool {
    bits != 0 && bits < POSITIVE_INFINITY
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_runtime_outcome_rule(previous, observed, result)))]
pub fn metric_runtime_outcome<T, E, D>(
    previous: Option<T>,
    observed: Option<Result<Result<T, E>, D>>,
) -> Option<T> {
    match observed {
        None => previous,
        Some(Ok(Ok(runtime))) => Some(runtime),
        Some(Ok(Err(_)) | Err(_)) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_candidate_outcome_rule(observed, result)))]
pub fn metric_candidate_outcome<T, E>(observed: Result<T, E>) -> (Option<T>, u64) {
    match observed {
        Ok(candidate) => (Some(candidate), 0),
        Err(_) => (None, 1),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_quantity_scale_rule(value@, result)))]
pub fn metric_quantity_scale(value: &[u8]) -> (usize, u64, u64) {
    let end = value.len();
    if end >= 2 && value[end - 1] == b'i' {
        match value[end - 2] {
            b'K' => return (end - 2, 1_024, 1),
            b'M' => return (end - 2, 1_048_576, 1),
            b'G' => return (end - 2, 1_073_741_824, 1),
            b'T' => return (end - 2, 1_099_511_627_776, 1),
            _ => {}
        }
    }
    if end != 0 {
        match value[end - 1] {
            b'm' => return (end - 1, 1, 1_000),
            b'k' => return (end - 1, 1_000, 1),
            b'M' => return (end - 1, 1_000_000, 1),
            b'G' => return (end - 1, 1_000_000_000, 1),
            _ => {}
        }
    }
    (end, 1, 1)
}

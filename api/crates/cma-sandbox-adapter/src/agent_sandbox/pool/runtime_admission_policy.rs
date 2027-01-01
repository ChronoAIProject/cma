//! Exact native publication authority and original retained retirement origin.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_admission_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_runtime_origin_rule(uid, member, expected_uid, expected_name, result)))]
pub fn retirement_origin_matches(
    uid: &str,
    member: Option<&str>,
    expected_uid: &str,
    expected_name: &str,
) -> bool {
    uid == expected_uid && matches!(member, Some(name) if name == expected_name)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_owner_rule(owner, deployment, result)))]
pub fn runtime_admission_owner_allowed(owner: Option<&str>, deployment: &str) -> bool {
    match owner {
        Some(owner) => owner == deployment,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_annotation_rule(native, key, requested, observed, result)))]
pub fn runtime_admission_annotation_allowed(
    native: bool,
    key: &str,
    requested: &str,
    observed: Option<&str>,
) -> bool {
    match observed {
        None => true,
        Some(value) => {
            native
                && (key == "cma/sandbox" || key == "cma/runtime-generation")
                && value == requested
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_mode_rule(has_spec, mode, result)))]
pub fn runtime_admission_mode_allowed(has_spec: bool, mode: Option<&str>) -> bool {
    !has_spec
        && match mode {
            Some(value) => value == "Running",
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_claim_rule(recorded, observed, result)))]
pub fn runtime_admission_claim_matches(
    recorded: (&str, &str, Option<&str>),
    observed: (&str, &str, Option<&str>),
) -> bool {
    recorded.0 == observed.0
        && recorded.1 == observed.1
        && match recorded.2 {
            Some(name) => matches!(observed.2, Some(actual) if actual == name),
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_generation_rule(observed, expected, result)))]
pub fn runtime_admission_generation(observed: Option<&str>, expected: &str) -> bool {
    matches!(observed, Some(value) if value == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_pool_image_rule(upgraded, running_original, result)))]
pub fn runtime_admission_pool_image(upgraded: bool, running_original: bool) -> bool {
    !upgraded && running_original
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_annotations_rule(observations@, native, result)))]
pub fn runtime_admission_annotations_allowed(
    observations: &[(&str, &str, Option<&str>)],
    native: bool,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observations.len(),
            runtime_annotations_prefix(observations@, native, index as int),
        decreases observations.len() - index,
    ))]
    while index < observations.len() {
        let (key, requested, observed) = observations[index];
        if !runtime_admission_annotation_allowed(native, key, requested, observed) {
            return false;
        }
        index += 1;
    }
    true
}

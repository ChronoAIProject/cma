//! Admission rules for rendering a runtime on its retained native Home.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;

#[cfg(verus_keep_ghost)]
include!("runtime_rendering_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_name_rule(recorded, requested, result)))]
pub fn retained_runtime_name_matches(recorded: Option<&str>, requested: &str) -> bool {
    matches!(recorded, Some(name) if name == requested)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resumed_runtime_generation_rule(native_vct, recorded, requested, result)))]
pub fn resumed_runtime_generation(native_vct: bool, recorded: u64, requested: u64) -> bool {
    native_vct && requested >= 2 && requested > recorded
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_mount_count_rule(observed, expected, result)))]
pub fn retained_runtime_mount_count_matches(observed: usize, expected: usize) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_mount_rule(observed, expected, result)))]
pub fn retained_runtime_mount_matches(
    observed: (&str, &str, Option<&str>, bool, &str),
    expected: (&str, &str, &str, &str),
) -> bool {
    let (name, path, sub_path, read_only, claim) = observed;
    let (expected_name, expected_path, expected_sub_path, expected_claim) = expected;
    name == expected_name
        && path == expected_path
        && matches!(sub_path, Some(value) if value == expected_sub_path)
        && !read_only
        && claim == expected_claim
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_mount_set_rule(count, home, state, transfer, result)))]
pub fn retained_runtime_mount_set_matches(
    count: bool,
    home: bool,
    state: bool,
    transfer: bool,
) -> bool {
    count && home && state && transfer
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_identity_rule(observed, retained, result)))]
pub fn retained_runtime_identity_matches(
    observed: (&str, &str, &str, u64, Option<&str>),
    retained: (&str, &str, &str, u64, &str),
) -> bool {
    let (fingerprint, sandbox, contract, generation, owner) = observed;
    let (recomputed, home_sandbox, current_contract, initial_generation, deployment) = retained;
    fingerprint == recomputed
        && sandbox == home_sandbox
        && contract == current_contract
        && generation >= initial_generation
        && matches!(owner, Some(value) if value == deployment)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_launch_rule(observed, expected, result)))]
pub fn retained_runtime_launch_matches(
    observed: (&str, Option<&str>, usize, Option<u64>, bool, bool),
    expected: (&str, &str),
) -> bool {
    let (image, command, argument_count, timeout, resources_match, has_reserved_metadata) =
        observed;
    image == expected.0
        && matches!(command, Some(value) if value == expected.1)
        && argument_count == 1
        && timeout.is_none()
        && resources_match
        && !has_reserved_metadata
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures retained_runtime_reserved_metadata_rule(keys@, annotation, found)))]
pub fn retained_runtime_has_reserved_metadata(keys: &[&str], annotation: &str) -> bool {
    let prefix = "cma/native-".as_bytes();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            prefix@ == "cma/native-".spec_bytes(),
            forall|i: int| 0 <= i < index ==>
                !retained_runtime_reserved_key(#[trigger] keys@[i], annotation),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        let key = keys[index];
        if key == annotation {
            return true;
        }
        let bytes = key.as_bytes();
        let mut matched = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant matched <= prefix.len(), matched <= bytes.len(),
                forall|i: int| 0 <= i < matched ==> #[trigger] bytes@[i] == prefix@[i],
            decreases prefix.len() - matched,
        ))]
        while matched < prefix.len() && matched < bytes.len() && bytes[matched] == prefix[matched] {
            matched += 1;
        }
        if matched == prefix.len() {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_environment_rule(observed, expected, has_token, result)))]
pub fn retained_runtime_environment_matches(
    observed: (Option<&str>, Option<&str>, Option<&str>),
    expected: (&str, &str, &str),
    has_token: bool,
) -> bool {
    !has_token
        && matches!(observed.0, Some(value) if value == expected.0)
        && matches!(observed.1, Some(value) if value == expected.1)
        && matches!(observed.2, Some(value) if value == expected.2)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_environment_home_rule(observed, expected, result)))]
pub fn retained_runtime_environment_home_matches(
    observed: (Option<&str>, Option<&str>, Option<&str>),
    expected: (&str, &str),
) -> bool {
    matches!(observed.0, Some(value) if value == expected.0)
        && matches!(observed.1, Some(value) if value == expected.1)
        && matches!(observed.2, Some(value) if value == expected.1)
}

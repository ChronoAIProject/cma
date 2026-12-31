//! Admission of the exact ready runtime container that answered a native receiver observation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_incarnation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_expected_container_rule(container_id, restarts, result)))]
pub fn receiver_expected_container(
    container_id: Option<&str>,
    restarts: Option<i32>,
) -> Option<&str> {
    match (container_id, restarts) {
        (Some(id), Some(count)) if !id.is_empty() && count >= 0 => Some(id),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_pod_layout_rule(host_network, ordinary_name, spec_ephemeral, status_ephemeral, restartable_init, result)))]
pub fn receiver_pod_layout(
    host_network: Option<bool>,
    ordinary_name: Option<&str>,
    spec_ephemeral: bool,
    status_ephemeral: bool,
    restartable_init: bool,
) -> bool {
    host_network != Some(true)
        && matches!(ordinary_name, Some(name) if name == "runtime")
        && !spec_ephemeral
        && !status_ephemeral
        && !restartable_init
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_status_container_rule(name, ready, id, expected_id, image, result)))]
pub fn receiver_status_container(
    name: &str,
    ready: bool,
    id: Option<&str>,
    expected_id: &str,
    image: &str,
) -> bool {
    name == "runtime" && ready && matches!(id, Some(id) if id == expected_id) && !image.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_positive_generation_rule(generation, result)))]
pub fn receiver_positive_generation(generation: Option<u64>) -> Option<u64> {
    match generation {
        Some(generation) if generation > 0 => Some(generation),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_generation_matches_rule(observed, retained, result)))]
pub fn receiver_generation_matches(observed: Option<u64>, retained: u64) -> bool {
    observed == Some(retained)
}

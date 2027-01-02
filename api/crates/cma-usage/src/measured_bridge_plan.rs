use crate::diagnostic_identity::same_optional_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_bridge_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BridgeResource<'a> {
    pub runtime_id: Option<&'a String>,
    pub runtime_generation: Option<u64>,
    pub home_id: Option<&'a String>,
    pub home_generation: Option<&'a String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BridgeParent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub resource: BridgeResource<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BridgeBinding<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub volume_uid: &'a str,
    pub runtime_generation: Option<u64>,
    pub compute: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BridgeProof<'a> {
    pub owner: &'a str,
    pub physical: &'a str,
    pub resource: BridgeResource<'a>,
    pub from: u64,
    pub until: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    bridge_parent_rule(parent, binding, result)
))]
pub fn bridge_parent_allows(parent: &BridgeParent<'_>, binding: &BridgeBinding<'_>) -> bool {
    binding.sandbox == parent.sandbox
        && binding.owner == parent.owner
        && matches!(parent.resource.home_generation, Some(value) if value.as_str() == binding.volume_uid)
        && (!binding.compute || binding.runtime_generation == parent.resource.runtime_generation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    bridge_resource_rule(compute, current, previous, result)
))]
pub fn bridge_resource_matches(
    compute: bool,
    current: &BridgeResource<'_>,
    previous: &BridgeResource<'_>,
) -> bool {
    same_optional_text(current.home_id, previous.home_id)
        && same_optional_text(current.home_generation, previous.home_generation)
        && (!compute
            || (same_optional_text(current.runtime_id, previous.runtime_id)
                && current.runtime_generation == previous.runtime_generation))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    bridge_start_rule(previous, current, owner, physical, compute, at, result)
))]
pub fn bridge_start(
    previous: Option<&BridgeProof<'_>>,
    current: &BridgeResource<'_>,
    owner: &str,
    physical: &str,
    compute: bool,
    at: u64,
) -> Option<u64> {
    let Some(previous) = previous else {
        return Some(at);
    };
    if !bridge_resource_matches(compute, current, &previous.resource)
        || previous.physical != physical
        || previous.owner != owner
        || at < previous.until
    {
        return None;
    }
    if at - previous.until <= 90 {
        Some(previous.from)
    } else {
        Some(at)
    }
}

use super::{completeness_rules::retained_text_matches, EvidenceError};
use crate::completeness_contract::compare_utf8;
use std::cmp::Ordering::Equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_bridge_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BridgeParent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub home_generation: Option<&'a str>,
    pub runtime_generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BridgeBinding<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub volume_uid: &'a str,
    pub runtime_generation: Option<u64>,
    pub compute: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    bridge_parent_rule(parent, binding, result)
))]
pub fn bridge_parent_allows(parent: BridgeParent<'_>, binding: BridgeBinding<'_>) -> bool {
    matches!(compare_utf8(binding.sandbox, parent.sandbox), Equal)
        && matches!(compare_utf8(binding.owner, parent.owner), Equal)
        && retained_text_matches(parent.home_generation, binding.volume_uid)
        && (!binding.compute || parent.runtime_generation == binding.runtime_generation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    bridge_resource_scope_rule(compute, same_home, same_runtime, result)
))]
pub fn bridge_resource_scope(compute: bool, same_home: bool, same_runtime: bool) -> bool {
    same_home && (!compute || same_runtime)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreviousBridge<'a> {
    pub from: u64,
    pub until: u64,
    pub owner: &'a str,
    pub physical: &'a str,
    pub same_resource: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    bridge_start_rule(previous, at, physical, owner, result)
))]
pub fn bridge_start(
    previous: Option<PreviousBridge<'_>>,
    at: u64,
    physical: &str,
    owner: &str,
) -> Result<u64, EvidenceError> {
    let Some(previous) = previous else {
        return Ok(at);
    };
    if !previous.same_resource
        || !matches!(compare_utf8(previous.physical, physical), Equal)
        || !matches!(compare_utf8(previous.owner, owner), Equal)
        || at < previous.until
    {
        return Err(EvidenceError::Corrupt);
    }
    if at - previous.until <= 90 {
        Ok(previous.from)
    } else {
        Ok(at)
    }
}

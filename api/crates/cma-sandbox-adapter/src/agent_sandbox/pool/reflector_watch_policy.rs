//! Bounded watch restart and witnessed-removal decisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reflector_watch_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_remove_evict_rule(remembered, already_present, result)))]
pub fn reflector_remove_evict(remembered: usize, already_present: bool) -> bool {
    remembered >= 256 && !already_present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_backoff_rule(previous_ms, result)))]
pub fn reflector_backoff(previous_ms: u64) -> u64 {
    if previous_ms >= 5_000 {
        10_000
    } else {
        previous_ms * 2
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_resource_version_expired_rule(code, result)))]
pub fn reflector_resource_version_expired(code: u16) -> bool {
    code == 410
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_accept_watch_version_rule(observed, result)))]
pub fn reflector_accept_watch_version(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(version) if !version.is_empty() => Some(version),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_pool_scope_rule(namespace, deployment, observed_namespace, observed_deployment, result)))]
pub fn reflector_pool_scope(
    namespace: &str,
    deployment: &str,
    observed_namespace: Option<&str>,
    observed_deployment: Option<&str>,
) -> bool {
    matches!(observed_namespace, Some(observed) if observed == namespace)
        && matches!(observed_deployment, Some(observed) if observed == deployment)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalWitness<T> {
    Clear,
    Record(T),
    RecordMissingUid,
    Keep,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_removal_rule(present, prior_uid, result)))]
pub fn reflector_removal<T>(present: bool, prior_uid: Option<Option<T>>) -> RemovalWitness<T> {
    if present {
        RemovalWitness::Clear
    } else {
        match prior_uid {
            Some(Some(uid)) => RemovalWitness::Record(uid),
            Some(None) => RemovalWitness::RecordMissingUid,
            None => RemovalWitness::Keep,
        }
    }
}

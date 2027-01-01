//! Admission and absence decisions over the existing native pool snapshot.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reflector_cache_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_cache_live_rule(pool_deleting, template_deleting, result)))]
pub fn reflector_cache_live(pool_deleting: bool, template_deleting: bool) -> bool {
    !pool_deleting && !template_deleting
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_cache_synced_rule(pools, templates, policies, result)))]
pub fn reflector_cache_synced(pools: bool, templates: bool, policies: bool) -> bool {
    pools && templates && policies
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_cache_absence_rule(synced, present, result)))]
pub fn reflector_cache_absence(synced: bool, present: bool) -> bool {
    synced && !present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_cache_deleting_uid_rule(observed, expected, result)))]
pub fn reflector_cache_deleting_uid(observed: Option<&str>, expected: Option<&str>) -> bool {
    match (observed, expected) {
        (Some(_), None) => true,
        (Some(observed), Some(expected)) => observed == expected,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_cache_removed_uid_rule(present, observed, expected, result)))]
pub fn reflector_cache_removed_uid(
    present: bool,
    observed: Option<&str>,
    expected: Option<&str>,
) -> bool {
    !present
        && matches!((observed, expected), (Some(observed), Some(expected)) if observed == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_cache_ready_spare_rule(observed, desired, ready, result)))]
pub fn reflector_cache_ready_spare(observed: bool, desired: u32, ready: u32) -> bool {
    observed && desired > 0 && ready > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum WatchKind {
    WarmPool,
    Template,
    NetworkPolicy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_restart_destination_rule(kind, result)))]
pub fn reflector_restart_destination(kind: WatchKind) -> (usize, &'static str) {
    match kind {
        WatchKind::WarmPool => (0, "sandboxwarmpool"),
        WatchKind::Template => (1, "sandboxtemplate"),
        WatchKind::NetworkPolicy => (2, "networkpolicy"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reflector_synced_lookup_rule(synced, observed, result)))]
pub fn reflector_synced_lookup<T>(synced: bool, observed: Option<T>) -> Option<Option<T>> {
    if synced {
        Some(observed)
    } else {
        None
    }
}

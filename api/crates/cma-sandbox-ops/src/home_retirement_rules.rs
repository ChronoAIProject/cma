//! Match Home retirement cleanup against the retained original authority.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_retirement_rules_spec.rs");

// Rule — An existing claim keeps its name and UID; any recorded allocation name must match the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_claim_matches_rule(original_name, original_uid, original_member, name, uid, member, result)))]
pub fn cleanup_claim_matches(
    original_name: &str,
    original_uid: &str,
    original_member: Option<&str>,
    name: &str,
    uid: &str,
    member: Option<&str>,
) -> bool {
    original_name == name
        && original_uid == uid
        && (original_member.is_none() || original_member == member)
}

// Rule — An existing member keeps its UID; any recorded PVC UID must match the receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_member_matches_rule(original_uid, original_pvc, uid, pvc, result)))]
pub fn cleanup_member_matches(
    original_uid: &str,
    original_pvc: Option<&str>,
    uid: &str,
    pvc: Option<&str>,
) -> bool {
    original_uid == uid && (original_pvc.is_none() || original_pvc == pvc)
}

// Rule — Multiple release targets or a dispatched allocation must retain grouped finality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grouped_home_release_rule(count, dispatched, result)))]
pub fn grouped_home_release(count: usize, dispatched: bool) -> bool {
    count > 1 || dispatched
}

// Rule — A canary admits only a selected canary pool with the exact requested image. Ordinary requests accept any pool selection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canary_pool_matches_rule(canary, result)))]
pub fn canary_pool_matches(canary: Option<Option<(bool, bool)>>) -> bool {
    match canary {
        None => true,
        Some(Some((cold_canary, image_matches))) => cold_canary && image_matches,
        Some(None) => false,
    }
}

// Rule — Cleanup may run only after the exact newly planned cleanup has already been committed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_plan_committed_rule(retained_matches, result)))]
pub fn cleanup_plan_committed(retained_matches: Option<bool>) -> bool {
    match retained_matches {
        Some(matches) => matches,
        None => false,
    }
}

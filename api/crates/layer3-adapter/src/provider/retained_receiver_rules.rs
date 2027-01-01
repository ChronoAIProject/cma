//! Complete owned-Pod evidence for a retained Runtime's predecessor.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_receiver_rules_spec.rs");

/// Rule — An absent member has no owned Pod. A replacement has exactly the named successor Pod.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_pod_cohort_rule(owned, successor, result)))]
pub fn exact_owned_pod(owned: &[&str], successor: Option<&str>) -> bool {
    match successor {
        None => owned.is_empty(),
        Some(uid) => owned.len() == 1 && owned[0] == uid,
    }
}

/// Rule — A replacement must be newer and retain the same provider revision and Pod around the observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replacement_observation_rule(old_generation, new_generation, member_version, reread_version, pod_uid, reread_pod_uid, result)))]
pub fn replacement_observation(
    old_generation: u64,
    new_generation: u64,
    member_version: &str,
    reread_version: &str,
    pod_uid: &str,
    reread_pod_uid: &str,
) -> bool {
    old_generation > 0
        && new_generation > old_generation
        && !member_version.is_empty()
        && member_version == reread_version
        && !pod_uid.is_empty()
        && pod_uid == reread_pod_uid
}

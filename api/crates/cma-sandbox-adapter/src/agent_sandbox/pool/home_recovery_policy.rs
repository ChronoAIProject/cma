//! Verify the original recorded claim before returning a recovered legacy home.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_recovery_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_recovery_claim_rule(recorded_name, desired_name, uid_valid, result)))]
pub fn home_recovery_claim(recorded_name: &str, desired_name: &str, uid_valid: bool) -> bool {
    recorded_name == desired_name && uid_valid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_recovery_origin_rule(request_matches, original_claim, observed_claim, original_uid, observed_uid, original_member, observed_member, result)))]
pub fn home_recovery_origin(
    request_matches: bool,
    original_claim: &str,
    observed_claim: &str,
    original_uid: &str,
    observed_uid: &str,
    original_member: Option<&str>,
    observed_member: Option<&str>,
) -> bool {
    request_matches
        && original_claim == observed_claim
        && original_uid == observed_uid
        && match original_member {
            None => true,
            Some(original) => matches!(observed_member, Some(observed) if observed == original),
        }
}

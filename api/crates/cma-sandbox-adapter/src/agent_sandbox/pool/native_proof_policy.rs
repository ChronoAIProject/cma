//! Reuse a native home proof only for the exact observed resource revisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_proof_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_claim_matches_rule(requested, desired, claimed_uid, retained_uid, result)))]
pub fn native_home_claim_matches(
    requested: &str,
    desired: &str,
    claimed_uid: Option<&str>,
    retained_uid: &str,
) -> bool {
    requested == desired && matches!(claimed_uid, Some(uid) if uid == retained_uid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_resource_revision_rule(deleting, uid, version, result)))]
pub fn native_home_resource_revision<'a>(
    deleting: bool,
    uid: Option<&'a str>,
    version: Option<&'a str>,
) -> Option<(&'a str, &'a str)> {
    match (deleting, uid, version) {
        (false, Some(uid), Some(version)) if !uid.is_empty() && !version.is_empty() => {
            Some((uid, version))
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeRevisionView<'a> {
    pub claim: (&'a str, &'a str),
    pub member: (&'a str, &'a str),
    pub volume: (&'a str, &'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_revision_reusable_rule(current, prior, result)))]
pub fn native_home_revision_reusable(
    current: Option<NativeRevisionView<'_>>,
    prior: Option<NativeRevisionView<'_>>,
) -> bool {
    match (current, prior) {
        (Some(current), Some(prior)) => {
            current.claim.0 == prior.claim.0
                && current.claim.1 == prior.claim.1
                && current.member.0 == prior.member.0
                && current.member.1 == prior.member.1
                && current.volume.0 == prior.volume.0
                && current.volume.1 == prior.volume.1
        }
        _ => false,
    }
}

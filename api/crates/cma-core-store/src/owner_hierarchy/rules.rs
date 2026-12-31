//! Decide whether an owner page row may be delivered and whether a snapshot archive is the completed one.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the joined access policy says about the owner of one Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PolicyOwner {
    /// The joined value is not a document.
    Malformed,
    /// The policy cannot be read for this Sandbox.
    Unreadable,
    Organization,
    Person,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PolicyRefusal {
    Duplicate,
    Malformed,
    Unreadable,
    Organization,
}

/// The stored object and its digest.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ArchiveIdentity<'a> {
    pub object_reference: &'a str,
    pub sha256: &'a str,
}

// Rule — An owner page delivers a Sandbox without a policy, or with exactly one policy that names a person. The first defect is reported.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures inventory_policy_rule(policies, first, refusal)))]
pub fn inventory_policy_refusal(
    policies: usize,
    first: Option<PolicyOwner>,
) -> Option<PolicyRefusal> {
    if policies > 1 {
        return Some(PolicyRefusal::Duplicate);
    }
    match first {
        None | Some(PolicyOwner::Person) => None,
        Some(PolicyOwner::Malformed) => Some(PolicyRefusal::Malformed),
        Some(PolicyOwner::Unreadable) => Some(PolicyRefusal::Unreadable),
        Some(PolicyOwner::Organization) => Some(PolicyRefusal::Organization),
    }
}

// Rule — A downloaded archive is delivered only under the object reference and the digest of the completed snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures archive_identity_rule(completed, downloaded, matches)))]
pub fn archive_is_the_completed_snapshot(
    completed: ArchiveIdentity<'_>,
    downloaded: ArchiveIdentity<'_>,
) -> bool {
    downloaded.object_reference == completed.object_reference
        && downloaded.sha256 == completed.sha256
}

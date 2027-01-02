//! Match a retained native Home origin against its allocation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_origin_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedNativeHome<'a> {
    pub same_home: bool,
    pub policy_digest: &'a str,
    pub claim_name: &'a str,
    pub resource_version: &'a str,
    pub valid_uids: bool,
    pub pool_name: &'a str,
    pub template_name: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpectedNativeHome<'a> {
    pub policy_digest: &'a str,
    pub legacy_claim_name: &'a str,
    pub v2_claim_name: &'a str,
    pub pool_name: &'a str,
    pub template_name: &'a str,
}

// Rule — The original Home, policy digest, supported claim name, resource version, three valid UIDs, pool name and template name must all match the allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures native_home_allocation_rule(retained, expected, matches)))]
pub fn native_home_allocation_matches(
    retained: &RetainedNativeHome<'_>,
    expected: &ExpectedNativeHome<'_>,
) -> bool {
    retained.same_home
        && retained.policy_digest == expected.policy_digest
        && (retained.claim_name == expected.legacy_claim_name
            || retained.claim_name == expected.v2_claim_name)
        && !retained.resource_version.is_empty()
        && retained.valid_uids
        && retained.pool_name == expected.pool_name
        && retained.template_name == expected.template_name
}

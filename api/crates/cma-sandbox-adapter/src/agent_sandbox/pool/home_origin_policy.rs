//! Qualify the original provider coordinates carried by a retained native Home.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_origin_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeOriginCoordinates<'a> {
    pub claim_name: &'a str,
    pub resource_version: &'a str,
    pub pool_digest: &'a str,
    pub pool_name: &'a str,
    pub template_name: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_origin_coordinates_rule(observed, expected, result)))]
pub fn home_origin_coordinates_match(
    observed: &HomeOriginCoordinates<'_>,
    expected: (&str, &str, &str, &str, &str),
) -> bool {
    let (legacy_claim, scoped_claim, pool_digest, pool_name, template_name) = expected;
    (observed.claim_name == legacy_claim || observed.claim_name == scoped_claim)
        && !observed.resource_version.is_empty()
        && observed.pool_digest == pool_digest
        && observed.pool_name == pool_name
        && observed.template_name == template_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_origin_authority_rule(request, coordinates, claim_uid, member_uid, pvc_uid, result)))]
pub fn home_origin_authority_matches(
    request: bool,
    coordinates: bool,
    claim_uid: bool,
    member_uid: bool,
    pvc_uid: bool,
) -> bool {
    request && coordinates && claim_uid && member_uid && pvc_uid
}

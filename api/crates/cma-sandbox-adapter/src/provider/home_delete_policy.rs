#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_delete_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HomeClaimFields<'a> {
    pub volume_id: &'a str,
    pub request_digest: &'a str,
    pub reference: &'a str,
    pub generation: &'a str,
    pub native: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeDeleteFence<'a> {
    pub reference: &'a str,
    pub uid: &'a str,
    pub resource_version: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures home_finality_scope_rule(original, configured, matched)))]
pub fn home_finality_scope(original: &str, configured: &str) -> bool {
    original == configured
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures home_delete_authority_rule(
    original, configured, operation_id, allowed
)))]
pub fn home_delete_authority(original: &str, configured: &str, operation_id: &str) -> bool {
    let scope_matches = home_finality_scope(original, configured);
    scope_matches && cma_runtime_wire::provider_finality::identifier(operation_id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures home_delete_fence_rule(
    recorded, observed, deleting, version, fence
)))]
pub fn home_delete_fence<'a>(
    recorded: HomeClaimFields<'a>,
    observed: HomeClaimFields<'_>,
    deleting: bool,
    version: Option<&'a str>,
) -> Option<HomeDeleteFence<'a>> {
    if recorded.volume_id != observed.volume_id
        || recorded.request_digest != observed.request_digest
        || recorded.reference != observed.reference
        || recorded.generation != observed.generation
        || recorded.native
        || observed.native
        || deleting
    {
        return None;
    }
    let resource_version = version?;
    if resource_version.is_empty() {
        return None;
    }
    Some(HomeDeleteFence {
        reference: recorded.reference,
        uid: recorded.generation,
        resource_version,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_claim_absence_rule(observed, result)))]
pub fn home_claim_absence<T, E>(observed: Result<Option<T>, E>) -> Result<bool, E> {
    match observed {
        Ok(claim) => Ok(claim.is_none()),
        Err(error) => Err(error),
    }
}

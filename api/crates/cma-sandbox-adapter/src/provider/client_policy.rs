//! Select cleanup authority and the original provider deletion route.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("client_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_preflight_rule(authority, reclaimer, result)))]
pub fn cleanup_preflight<A, R>(authority: Option<A>, reclaimer: Option<R>) -> Option<(A, R)> {
    match (authority, reclaimer) {
        (Some(authority), Some(reclaimer)) => Some((authority, reclaimer)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_authority_rule(verification, result)))]
pub fn cleanup_authority_allows(verification: Option<bool>) -> bool {
    !matches!(verification, Some(false))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupDeleteRoute<R, H> {
    Fenced(R, H),
    Unfenced(H),
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures cleanup_delete_route_rule(reclaimer, handle, route)))]
pub fn cleanup_delete_route<R, H>(reclaimer: Option<R>, handle: H) -> CleanupDeleteRoute<R, H> {
    match reclaimer {
        Some(reclaimer) => CleanupDeleteRoute::Fenced(reclaimer, handle),
        None => CleanupDeleteRoute::Unfenced(handle),
    }
}

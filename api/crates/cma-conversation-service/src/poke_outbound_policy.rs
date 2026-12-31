//! Admission and routing of an outbound wake.

use crate::prepared_wake_policy::WakeRoute;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("poke_outbound_policy_spec.rs");

// Rule — A recent WarmPool wake keeps its exact deadline. Other recent wakes are rate limited.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures poke_recent_wake_rule(warm_pool, &recent, &next)))]
pub fn poke_recent_wake<T>(warm_pool: bool, recent: Option<T>) -> Result<Option<T>, ()> {
    match recent {
        Some(until) if warm_pool => Ok(Some(until)),
        Some(_) => Err(()),
        None => Ok(None),
    }
}

// Rule — Resolve a wake from the exact current view. A remote owner needs an installed peer transport.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures poke_route_rule(view_owner, local, peer_installed, route)))]
pub fn poke_route<'a>(
    view_owner: Option<Option<&'a str>>,
    local: &str,
    peer_installed: bool,
) -> WakeRoute<&'a str> {
    match view_owner {
        None => WakeRoute::NoCurrentView,
        Some(None) => WakeRoute::NoOwner,
        Some(Some(owner)) if owner == local => WakeRoute::Local,
        Some(Some(owner)) if peer_installed => WakeRoute::Peer(owner),
        Some(Some(_)) => WakeRoute::Unrouted,
    }
}

// RFC 9110, section 15.3.5.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_NO_CONTENT: u16 = 204;

// Rule — An ordinary remote wake is delivered only by an HTTP 204 acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(delivered => ensures poke_delivered_rule(status, delivered)))]
pub fn poke_delivered(status: u16) -> bool {
    status == HTTP_NO_CONTENT
}

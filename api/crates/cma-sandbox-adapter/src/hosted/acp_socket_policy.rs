//! Preserve exact socket frame and write-scope admission.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_socket_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteScopeRoute {
    Missing,
    Foreign,
    Owned,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures socket_write_scope_rule(observed, route)))]
pub fn write_scope_route(observed: Option<bool>) -> WriteScopeRoute {
    match observed {
        None => WriteScopeRoute::Missing,
        Some(false) => WriteScopeRoute::Foreign,
        Some(true) => WriteScopeRoute::Owned,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures socket_frame_owner_rule(owned, allowed)))]
pub fn socket_frame_owned(owned: bool) -> bool {
    owned
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures socket_outgoing_route_rule(admitted, charged, owned, allowed)))]
pub fn outgoing_socket_matches(admitted: bool, charged: bool, owned: Option<bool>) -> bool {
    (!admitted && !charged) || (admitted && charged && matches!(owned, Some(true)))
}

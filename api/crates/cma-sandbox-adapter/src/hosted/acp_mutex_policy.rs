//! Preserve admission of the original platform mutex backing.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_mutex_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutexBackingRoute {
    Legacy,
    Unsupported,
    Reserve(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures mutex_backing_route_rule(admitted, platform_bytes, route)))]
pub fn mutex_backing_route(admitted: bool, platform_bytes: Option<usize>) -> MutexBackingRoute {
    match (admitted, platform_bytes) {
        (false, _) => MutexBackingRoute::Legacy,
        (true, None) => MutexBackingRoute::Unsupported,
        (true, Some(bytes)) => MutexBackingRoute::Reserve(bytes),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(initialize => ensures mutex_backing_initialize_rule(reserved, initialize)))]
pub fn mutex_backing_initialize(reserved: bool) -> bool {
    reserved
}

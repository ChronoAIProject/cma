//! Exact default desktop readiness and port selection.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — An older receiver may provide advisory readiness only with no expected boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_readiness_allowed_rule(expected_boot, result)))]
pub fn desktop_readiness_allowed(expected_boot: Option<&str>) -> bool {
    expected_boot.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DesktopPortRoute<T> {
    Owned(T),
    Fallback,
}

// Rule — Select the supplied exact owned desktop port whenever it exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_port_route_rule(port, result)))]
pub fn desktop_port_route<T>(port: Option<T>) -> DesktopPortRoute<T> {
    match port {
        Some(port) => DesktopPortRoute::Owned(port),
        None => DesktopPortRoute::Fallback,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DesktopPostState {
    NotStarted,
    Pending,
    Response,
}

// Rule — Report receipt evidence first, then actual send presence, then absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_post_state_rule(started, response, result)))]
pub fn desktop_post_state(started: bool, response: bool) -> DesktopPostState {
    if response {
        DesktopPostState::Response
    } else if started {
        DesktopPostState::Pending
    } else {
        DesktopPostState::NotStarted
    }
}

// Rule — Observe desktop refusal state only on an unavailable HTTP response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_refusal_response_rule(status, result)))]
pub fn desktop_refusal_response(status: u16) -> bool {
    status == 503
}

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_failure_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureRoutes {
    pub capturing: bool,
    pub observing: bool,
}

// Rule — A failed exchange may be observed only while its capture or observation scope is active.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receiver_capture_route_rule(routes)))]
pub fn capture_routes(routes: CaptureRoutes) -> bool {
    routes.capturing || routes.observing
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConnectionObservation {
    Refused,
    Reset,
    Timeout,
    Other,
}

// Rule — Only a refused, reset or timed-out I/O cause is treated as this receiver connection loss.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receiver_connection_lost_rule(observed)))]
pub fn receiver_connection_lost(observed: ConnectionObservation) -> bool {
    matches!(
        observed,
        ConnectionObservation::Refused
            | ConnectionObservation::Reset
            | ConnectionObservation::Timeout
    )
}

// Rule — An authority may supply its owner only while its observed authority is current.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receiver_capture_current_rule(current)))]
pub fn capture_authority_current(current: bool) -> bool {
    current
}

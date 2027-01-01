use cma_sandbox_adapter::receiver_failure_rules::{
    capture_authority_current, capture_routes, receiver_connection_lost, CaptureRoutes,
    ConnectionObservation,
};
use vstd::prelude::*;

verus! {

pub fn check_receiver_capture_route(capturing: bool, observing: bool) {
    let allowed = capture_routes(CaptureRoutes { capturing, observing });
    assert(allowed == (capturing || observing)); // checks receiver_capture_route_rule with receiver_failure_scope_client::check_receiver_capture_route in receiver_failure::tests::receiver_failure_capture_preserves_exact_authority_and_first_observation
    let absent = capture_routes(CaptureRoutes { capturing: false, observing: false });
    let observed = capture_routes(CaptureRoutes { capturing: false, observing: true });
    assert(!absent && observed);
}

pub fn check_receiver_connection_loss(observed: ConnectionObservation) {
    let ghost ignored = observed is Other;
    let lost = receiver_connection_lost(observed);
    assert(lost != ignored); // checks receiver_connection_lost_rule with receiver_failure_scope_client::check_receiver_connection_loss in receiver_failure::tests::receiver_connection_scan_checks_exact_io_kinds_and_actual_sources
    let refused = receiver_connection_lost(ConnectionObservation::Refused);
    let reset = receiver_connection_lost(ConnectionObservation::Reset);
    let timeout = receiver_connection_lost(ConnectionObservation::Timeout);
    let other = receiver_connection_lost(ConnectionObservation::Other);
    assert(refused && reset && timeout && !other);
}

pub fn check_receiver_capture_current(current: bool) {
    let allowed = capture_authority_current(current);
    assert(allowed == current); // checks receiver_capture_current_rule with receiver_failure_scope_client::check_receiver_capture_current in receiver_failure::tests::receiver_failure_capture_preserves_exact_authority_and_first_observation
    let revoked = capture_authority_current(false);
    assert(!revoked);
}

}

verus! {

pub open spec fn receiver_capture_route_rule(routes: CaptureRoutes) -> bool {
    !(!routes.capturing && !routes.observing)
}

pub open spec fn receiver_connection_lost_rule(observed: ConnectionObservation) -> bool {
    !(observed is Other)
}

pub open spec fn receiver_capture_current_rule(current: bool) -> bool {
    current
}

}

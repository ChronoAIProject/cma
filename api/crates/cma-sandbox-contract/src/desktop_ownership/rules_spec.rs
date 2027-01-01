verus! {

pub open spec fn desktop_readiness_allowed_rule(expected_boot: Option<&str>, result: bool) -> bool {
    result <==> expected_boot.is_none()
}

pub open spec fn desktop_port_route_rule<T>(port: Option<T>, result: DesktopPortRoute<T>) -> bool {
    match port { Some(port) => result == DesktopPortRoute::Owned(port), None => result is Fallback }
}

pub open spec fn desktop_post_state_rule(started: bool, response: bool, result: DesktopPostState) -> bool {
    &&& response ==> result is Response
    &&& !response && started ==> result is Pending
    &&& !response && !started ==> result is NotStarted
}

pub open spec fn desktop_refusal_response_rule(status: u16, result: bool) -> bool {
    result <==> status == 503
}

}

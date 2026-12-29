verus! {

pub open spec fn desktop_header_single_rule<T>(first: Option<T>, repeated: bool) -> Option<T> {
    if repeated { None } else { first }
}

pub open spec fn desktop_header_state_rule(value: Option<&[u8]>) -> Option<&'static str> {
    match value {
        Some(bytes) if bytes@ =~= seq![b'f', b'a', b'i', b'l', b'e', b'd'] => Some("failed"),
        Some(bytes) if bytes@ =~= seq![b's', b't', b'a', b'r', b't', b'i', b'n', b'g'] => Some("starting"),
        _ => None,
    }
}

pub open spec fn desktop_header_failed_rule(state: Option<&str>) -> bool {
    match state {
        Some(value) => value@ == "failed"@,
        None => false,
    }
}

}

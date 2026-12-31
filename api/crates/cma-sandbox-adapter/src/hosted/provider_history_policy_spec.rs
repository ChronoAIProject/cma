verus! {

pub open spec fn history_agent_byte(value: u8) -> bool {
    (48 <= value <= 57) || (65 <= value <= 90) || (97 <= value <= 122)
        || value == 45 || value == 46 || value == 95
}

pub open spec fn history_agent_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (1 <= bytes.len() <= 64
        && !(bytes.len() == 1 && bytes[0] == 46)
        && !(bytes.len() == 2 && bytes[0] == 46 && bytes[1] == 46)
        && forall |i: int| 0 <= i < bytes.len() ==> history_agent_byte(#[trigger] bytes[i]))
}

pub open spec fn history_native_route_rule<Binding>(binding: Option<&Binding>, result: bool) -> bool {
    result == (binding is Some)
}

pub open spec fn history_http_status_rule(status: u16, result: Option<HistoryFailure>) -> bool {
    &&& (result is None) == (200 <= status < 300)
    &&& (result == Some(HistoryFailure::UpstreamRedirect)) == (300 <= status < 400)
    &&& (result == Some(HistoryFailure::UpstreamClient)) == (400 <= status < 500)
    &&& (result == Some(HistoryFailure::UpstreamServer)) == (status < 200 || status >= 500)
}

pub open spec fn history_failure_reason_rule(
    original: HistoryFailure, capacity: bool, unsupported: bool, result: HistoryFailure,
) -> bool {
    if capacity { result == HistoryFailure::Capacity }
    else if unsupported { result == HistoryFailure::Unsupported }
    else { result == original }
}

pub open spec fn history_io_reason_rule(
    timeout: bool, fallback: HistoryFailure, result: HistoryFailure,
) -> bool {
    if timeout { result == HistoryFailure::Timeout } else { result == fallback }
}

pub open spec fn history_declared_body_rule(length: Option<u64>, result: bool) -> bool {
    !result <==> (length matches Some(bytes) && bytes > 67_108_864)
}

pub open spec fn history_chunk_rule(retained: usize, incoming: usize, result: bool) -> bool {
    result == (incoming == 0 || retained as int + incoming as int <= 67_108_864)
}

}

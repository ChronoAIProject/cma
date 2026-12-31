verus! {

pub open spec fn key_fetch_request_rule(url: &str, limit: usize, request: (&str, usize)) -> bool {
    request.0@ == url@ && request.1 == limit
}

pub open spec fn key_response_rule(status: u16, response: KeyResponse) -> bool {
    match response {
        KeyResponse::ReadBody => 200 <= status <= 299,
        KeyResponse::ReadRetryHint => status == 429,
        KeyResponse::Retry(cause) => (status == 502 && cause is Http502)
            || (status == 503 && cause is Http503),
        KeyResponse::Refuse => !(200 <= status <= 299 || status == 429 || status == 502 || status == 503),
    }
}

pub open spec fn announced_length_rule(announced: Option<u64>, limit: u64, result: bool) -> bool {
    result == (announced is None || announced->Some_0 <= limit)
}

pub open spec fn key_body_length_rule(received: usize, chunk: usize, limit: usize, result: bool) -> bool {
    result == (received as int + chunk as int <= limit as int || limit == usize::MAX)
}

pub open spec fn body_failure_rule(timed_out: bool, cause: TransportCause) -> bool {
    (cause is BodyTimeout && timed_out) || (cause is BodyRead && !timed_out)
}

pub open spec fn connection_source_rule(source: IoSource, result: bool) -> bool {
    result == !(source is Other)
}

pub open spec fn request_failure_rule(timed_out: bool, connection: bool, result: Option<TransportCause>) -> bool {
    match result {
        Some(cause) => (cause is Timeout && timed_out) || (cause is Connection && !timed_out && connection),
        None => !timed_out && !connection,
    }
}

}

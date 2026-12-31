use super::TransportCause;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transport_spec.rs");

/// Rule — The HTTP request borrows the caller's URL and retains its exact body limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_fetch_request_rule(url, limit, result)))]
pub fn key_fetch_request(url: &str, limit: usize) -> (&str, usize) {
    (url, limit)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyResponse {
    ReadBody,
    ReadRetryHint,
    Retry(TransportCause),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_response_rule(status, result)))]
pub fn key_response(status: u16) -> KeyResponse {
    match status {
        200..=299 => KeyResponse::ReadBody,
        429 => KeyResponse::ReadRetryHint,
        502 => KeyResponse::Retry(TransportCause::Http502),
        503 => KeyResponse::Retry(TransportCause::Http503),
        _ => KeyResponse::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures announced_length_rule(announced, limit, result)))]
pub fn allows_announced_length(announced: Option<u64>, limit: u64) -> bool {
    match announced {
        Some(length) => length <= limit,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_body_length_rule(received, chunk, limit, result)))]
pub fn allows_key_body_chunk(received: usize, chunk: usize, limit: usize) -> bool {
    received.saturating_add(chunk) <= limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_failure_rule(timed_out, result)))]
pub fn key_body_failure(timed_out: bool) -> TransportCause {
    if timed_out {
        TransportCause::BodyTimeout
    } else {
        TransportCause::BodyRead
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IoSource {
    Reset,
    Aborted,
    NotConnected,
    BrokenPipe,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_source_rule(source, result)))]
pub fn connection_source(source: IoSource) -> bool {
    match source {
        IoSource::Reset | IoSource::Aborted | IoSource::NotConnected | IoSource::BrokenPipe => true,
        IoSource::Other => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_failure_rule(timed_out, connection, result)))]
pub fn key_request_failure(timed_out: bool, connection: bool) -> Option<TransportCause> {
    if timed_out {
        Some(TransportCause::Timeout)
    } else if connection {
        Some(TransportCause::Connection)
    } else {
        None
    }
}

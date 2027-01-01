//! Raw usage response decisions before and after polling its bounded body.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("nyxid_response_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NyxIdResponseStart {
    Absent,
    Unauthorized,
    Forbidden,
    RateLimited,
    Unavailable,
    ReadBody,
    ReadConflictBody,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NyxIdResponseBody {
    Accepted,
    CursorChanged,
    Prerequisite,
    Conflict,
    Invalid,
}

// HTTP status codes are from RFC 9110 sections 15.3, 15.5 and 15.6 and RFC 6585 section 4.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_OK: u16 = 200;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_CREATED: u16 = 201;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_UNAUTHORIZED: u16 = 401;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_FORBIDDEN: u16 = 403;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_NOT_FOUND: u16 = 404;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_CONFLICT: u16 = 409;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_TOO_MANY_REQUESTS: u16 = 429;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SERVER_ERROR_START: u16 = 500;

// NyxID usage v1 allows 512 KiB per request. CMA applies that same limit to the streamed reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const USAGE_BODY_LIMIT: usize = 512 * 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    nyxid_completeness_status_rule(status, allowed)
))]
pub fn nyxid_completeness_status(status: Option<&str>) -> bool {
    match status {
        Some(value) => value == "pending" || value == "validated"
            || value == "superseded" || value == "rejected",
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures nyxid_response_start_rule(status, get, action)))]
pub fn nyxid_response_start(status: u16, get: bool) -> NyxIdResponseStart {
    match status {
        HTTP_NOT_FOUND if get => NyxIdResponseStart::Absent,
        HTTP_UNAUTHORIZED => NyxIdResponseStart::Unauthorized,
        HTTP_FORBIDDEN => NyxIdResponseStart::Forbidden,
        HTTP_CONFLICT => NyxIdResponseStart::ReadConflictBody,
        HTTP_TOO_MANY_REQUESTS => NyxIdResponseStart::RateLimited,
        HTTP_SERVER_ERROR_START..=u16::MAX => NyxIdResponseStart::Unavailable,
        _ => NyxIdResponseStart::ReadBody,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    nyxid_response_body_rule(status, get, path@, code, action)
))]
pub fn nyxid_response_body(
    status: u16,
    get: bool,
    path: &[&str],
    code: Option<&str>,
) -> NyxIdResponseBody {
    if status == HTTP_CONFLICT {
        let cursor_route = path.len() != 0 && path[0] == "usage-cursors";
        return match code {
            Some(code) if get && cursor_route && code == "conflict" => NyxIdResponseBody::CursorChanged,
            Some(code) if code == "stream_not_open"
                || code == "predecessor_missing"
                || code == "statement_predecessor_missing" => NyxIdResponseBody::Prerequisite,
            _ => NyxIdResponseBody::Conflict,
        };
    }
    if status == HTTP_OK || (!get && status == HTTP_CREATED) {
        NyxIdResponseBody::Accepted
    } else {
        NyxIdResponseBody::Invalid
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures nyxid_request_body_rule(length, allowed)))]
pub fn nyxid_request_body(length: usize) -> bool {
    0 < length && length <= USAGE_BODY_LIMIT
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures nyxid_response_chunk_rule(length, chunk, allowed)))]
pub fn nyxid_response_chunk(length: usize, chunk: usize) -> bool {
    length.saturating_add(chunk) <= USAGE_BODY_LIMIT
}

#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures nyxid_retry_after_rule(delta, date, seconds)))]
pub fn nyxid_retry_after(delta: Option<u64>, date: Option<u64>) -> u64 {
    let seconds = match (delta, date) {
        (Some(seconds), _) | (None, Some(seconds)) => seconds,
        (None, None) => 30,
    };
    seconds.max(1).min(3600)
}

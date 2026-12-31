//! Exact inputs and failure classes for provider history.
use std::time::Duration;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_history_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_HISTORY_BYTES: usize = 64 * 1024 * 1024;
pub const HISTORY_TIMEOUT: Duration = Duration::from_secs(120);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryFailure {
    EndpointUnavailable,
    Unsupported,
    Timeout,
    Capacity,
    TransportUnavailable,
    UpstreamRedirect,
    UpstreamClient,
    UpstreamServer,
    BodyUnavailable,
    TooLarge,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_agent_rule(bytes@, result)))]
pub fn history_agent_allowed(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if (bytes.len() == 1 && bytes[0] == b'.')
        || (bytes.len() == 2 && bytes[0] == b'.' && bytes[1] == b'.')
    {
        return false;
    }
    bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == history_agent_byte(*byte)))]
        |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'.' | b'_' | b'-'),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_native_route_rule(binding, result)))]
pub fn history_uses_native_transport<Binding>(binding: Option<&Binding>) -> bool {
    binding.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_http_status_rule(status, result)))]
pub fn history_http_status(status: u16) -> Option<HistoryFailure> {
    match status {
        200..=299 => None,
        300..=399 => Some(HistoryFailure::UpstreamRedirect),
        400..=499 => Some(HistoryFailure::UpstreamClient),
        _ => Some(HistoryFailure::UpstreamServer),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_failure_reason_rule(original, capacity, unsupported, result)))]
pub fn history_failure_reason(
    original: HistoryFailure,
    capacity: bool,
    unsupported: bool,
) -> HistoryFailure {
    if capacity {
        HistoryFailure::Capacity
    } else if unsupported {
        HistoryFailure::Unsupported
    } else {
        original
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_io_reason_rule(timeout, fallback, result)))]
pub fn history_io_reason(timeout: bool, fallback: HistoryFailure) -> HistoryFailure {
    if timeout {
        HistoryFailure::Timeout
    } else {
        fallback
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_declared_body_rule(length, result)))]
pub fn history_declared_body_fits(length: Option<u64>) -> bool {
    match length {
        Some(length) => length <= MAX_HISTORY_BYTES as u64,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_chunk_rule(retained, incoming, result)))]
pub fn history_chunk_fits(retained: usize, incoming: usize) -> bool {
    incoming <= MAX_HISTORY_BYTES.saturating_sub(retained)
}

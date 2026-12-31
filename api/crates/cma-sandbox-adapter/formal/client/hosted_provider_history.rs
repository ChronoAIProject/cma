use cma_sandbox_adapter::provider_history_policy::{
    history_agent_allowed, history_chunk_fits, history_declared_body_fits, history_failure_reason,
    history_http_status, history_io_reason, history_uses_native_transport, HistoryFailure,
};
use vstd::prelude::*;

verus! {

pub fn check_history_agent(bytes: &[u8]) {
    let actual = history_agent_allowed(bytes);
    let period = history_agent_allowed(&[46u8]);
    let parent = history_agent_allowed(&[46u8, 46u8]);
    let leading_period = history_agent_allowed(&[46u8, 65u8]);
    let encoded_separator = history_agent_allowed(&[37u8, 50u8, 70u8]);
    assert(!period && !parent && leading_period && !encoded_separator // checks history_agent_rule with hosted_provider_history::check_history_agent in hosted_provider_history::history_agent_paths_keep_the_original_grammar
        && (actual == (1 <= bytes@.len() <= 64
            && !(bytes@.len() == 1 && bytes@[0] == 46)
            && !(bytes@.len() == 2 && bytes@[0] == 46 && bytes@[1] == 46)
            && forall |i: int| 0 <= i < bytes@.len() ==> {
                let b = #[trigger] bytes@[i];
                (b'0' <= b <= b'9') || (b'A' <= b <= b'Z') || (b'a' <= b <= b'z')
                    || b == b'-' || b == b'.' || b == b'_'
            })));
}

pub fn check_history_native_route(binding: Option<&u32>) {
    let actual = history_uses_native_transport(binding);
    let bound = history_uses_native_transport(Some(&12u32));
    let unbound = history_uses_native_transport(None::<&u32>);
    assert(actual == (binding is Some) && bound && !unbound); // checks history_native_route_rule with hosted_provider_history::check_history_native_route in hosted_provider_history::history_routes_and_diagnostics_keep_the_original_cases
}

pub fn check_history_http_status(status: u16) {
    let actual = history_http_status(status);
    let early = history_http_status(199);
    let last_ok = history_http_status(299);
    let first_redirect = history_http_status(300);
    let last_redirect = history_http_status(399);
    let first_client = history_http_status(400);
    let last_client = history_http_status(499);
    let first_server = history_http_status(500);
    let ghost expected = if status < 200 || status >= 500 { Some(HistoryFailure::UpstreamServer) }
        else if status >= 400 { Some(HistoryFailure::UpstreamClient) }
        else if status >= 300 { Some(HistoryFailure::UpstreamRedirect) }
        else { None };
    assert(actual == expected && early == Some(HistoryFailure::UpstreamServer) // checks history_http_status_rule with hosted_provider_history::check_history_http_status in hosted_provider_history::history_routes_and_diagnostics_keep_the_original_cases
        && last_ok is None
        && first_redirect == Some(HistoryFailure::UpstreamRedirect)
        && last_redirect == first_redirect
        && first_client == Some(HistoryFailure::UpstreamClient)
        && last_client == first_client && first_server == early);
}

pub fn check_history_failure_reason(original: HistoryFailure, capacity: bool, unsupported: bool) {
    let actual = history_failure_reason(original, capacity, unsupported);
    let capacity_priority = history_failure_reason(HistoryFailure::Timeout, true, true);
    let unsupported_only = history_failure_reason(HistoryFailure::Timeout, false, true);
    let fallback = history_failure_reason(HistoryFailure::BodyUnavailable, false, false);
    assert((if capacity { actual == HistoryFailure::Capacity } // checks history_failure_reason_rule with hosted_provider_history::check_history_failure_reason in hosted_provider_history::history_routes_and_diagnostics_keep_the_original_cases
        else if unsupported { actual == HistoryFailure::Unsupported } else { actual == original })
        && capacity_priority == HistoryFailure::Capacity
        && unsupported_only == HistoryFailure::Unsupported
        && fallback == HistoryFailure::BodyUnavailable);
}

pub fn check_history_io_reason(is_timeout: bool, fallback: HistoryFailure) {
    let actual = history_io_reason(is_timeout, fallback);
    let timeout_before_send = history_io_reason(true, HistoryFailure::TransportUnavailable);
    let body_error = history_io_reason(false, HistoryFailure::BodyUnavailable);
    assert(actual == (if is_timeout { HistoryFailure::Timeout } else { fallback }) // checks history_io_reason_rule with hosted_provider_history::check_history_io_reason in hosted_provider_history::history_routes_and_diagnostics_keep_the_original_cases
        && timeout_before_send == HistoryFailure::Timeout && body_error == HistoryFailure::BodyUnavailable);
}

pub fn check_history_declared_body(length: Option<u64>) {
    let actual = history_declared_body_fits(length);
    let absent = history_declared_body_fits(None);
    let exact = history_declared_body_fits(Some(67_108_864));
    let over = history_declared_body_fits(Some(67_108_865));
    assert(actual == (match length { None => true, Some(bytes) => bytes <= 67_108_864 }) // checks history_declared_body_rule with hosted_provider_history::check_history_declared_body in hosted_provider_history::history_body_bounds_keep_exact_equality
        && absent && exact && !over);
}

pub fn check_history_chunk(retained: usize, incoming: usize) {
    let actual = history_chunk_fits(retained, incoming);
    let exact = history_chunk_fits(67_108_863, 1);
    let over = history_chunk_fits(67_108_864, 1);
    let empty = history_chunk_fits(usize::MAX, 0);
    assert(actual == (incoming == 0 || retained as int + incoming as int <= 67_108_864) // checks history_chunk_rule with hosted_provider_history::check_history_chunk in hosted_provider_history::history_body_bounds_keep_exact_equality
        && exact && !over && empty);
}

}

use cma_service_auth::{
    allows_announced_length, allows_key_body_chunk, clear_lost_refresh, connection_source,
    endpoint_full, endpoint_referenced, key_body_failure, key_http_policy, key_request_failure,
    key_response, signing_keys::TransportCause, IoSource, KeyHttpPolicy, KeyResponse,
    KeyTotalTimeout,
};
use vstd::prelude::*;

verus! {

pub fn check_key_cache_defaults<T>(ttl: T, limit: usize) {
    let defaults = cma_service_auth::key_cache_defaults(ttl, limit);
    assert(defaults.ttl == ttl && defaults.max_endpoints == limit && defaults.cooldown_seconds == 5 && defaults.max_body_bytes == 32_768); // checks key_cache_defaults_rule as key-cache-defaults with signing_key_custody::check_key_cache_defaults in signing_key_custody::http_refresh_distinguishes_retry_hint_and_body_bounds
}

pub fn check_refresh_preparation<S, R>(sender: S, joined: R, caller: R) {
    let retained = cma_service_auth::prepare_refresh(sender, joined, caller);
    let concrete = cma_service_auth::prepare_refresh(17u32, 5u64, 9u64);
    use cma_service_auth::RefreshStart;
    assert(retained.0@[0] == RefreshStart::InstallReceiver(joined) && retained.0@[1] == RefreshStart::SpawnTask(sender) && retained.1 == caller // checks prepared_refresh_rule as key-refresh-prepare with signing_key_custody::check_refresh_preparation in signing_key_custody::cache_refresh_survives_cancellation_of_its_first_waiter
        && concrete.0@[0] == RefreshStart::InstallReceiver(5u64)
        && concrete.0@[1] == RefreshStart::SpawnTask(17u32) && concrete.1 == 9u64);
}

pub fn check_key_fetch_request(url: &str, limit: usize) {
    let request = cma_service_auth::key_fetch_request(url, limit);
    let zero = cma_service_auth::key_fetch_request("http://fixture.test/keys?slot=7", 0);
    assert(request.0@ == url@ && request.1 == limit && zero.0@ == "http://fixture.test/keys?slot=7"@ && zero.1 == 0); // checks key_fetch_request_rule as key-fetch-request with signing_key_custody::check_key_fetch_request in signing_key_custody::http_refresh_distinguishes_retry_hint_and_body_bounds
}

pub fn check_key_http_policy<T>(override_timeout: T) {
    let KeyHttpPolicy::NoRedirects {
        connect_timeout_seconds: explicit_connect,
        total_timeout: explicit_total,
    } = key_http_policy(Some(override_timeout));
    let KeyHttpPolicy::NoRedirects {
        connect_timeout_seconds: default_connect,
        total_timeout: default_total,
    } = key_http_policy::<T>(None);
    assert(explicit_connect == 1 && default_connect == 1 && explicit_total == KeyTotalTimeout::Explicit(override_timeout) && default_total == KeyTotalTimeout::DefaultSeconds(3)); // checks key_http_policy_rule as key-http-policy with signing_key_custody::check_key_http_policy in signing_key_custody::signing_key_http_does_not_follow_a_redirect_to_valid_keys
}

pub fn check_key_response() {
    let first = key_response(200);
    let last = key_response(299);
    let redirect = key_response(300);
    let throttled = key_response(429);
    let gateway = key_response(502);
    let unavailable = key_response(503);
    let internal = key_response(500);
    assert(first is ReadBody && last is ReadBody && redirect is Refuse && throttled is ReadRetryHint && gateway == KeyResponse::Retry(TransportCause::Http502) && unavailable == KeyResponse::Retry(TransportCause::Http503) && internal is Refuse); // checks key_response_rule as key-response with signing_key_custody::check_key_response in signing_key_custody::http_refresh_distinguishes_retry_hint_and_body_bounds
}

pub fn check_announced_length() {
    let missing = allows_announced_length(None, 0);
    let exact = allows_announced_length(Some(4), 4);
    let extra = allows_announced_length(Some(5), 4);
    assert(missing && exact && !extra); // checks announced_length_rule as key-announced-length with signing_key_custody::check_announced_length in signing_key_custody::http_refresh_distinguishes_retry_hint_and_body_bounds
}

pub fn check_body_length() {
    let exact = allows_key_body_chunk(2, 2, 4);
    let extra = allows_key_body_chunk(2, 3, 4);
    let overflow = allows_key_body_chunk(usize::MAX, 1, usize::MAX);
    assert(exact && !extra && overflow); // checks key_body_length_rule as key-body-length with signing_key_custody::check_body_length in signing_key_custody::http_refresh_distinguishes_retry_hint_and_body_bounds
}

pub fn check_body_failure() {
    let timeout = key_body_failure(true);
    let read = key_body_failure(false);
    assert(timeout is BodyTimeout && read is BodyRead); // checks body_failure_rule as key-body-failure with signing_key_custody::check_body_failure in signing_key_custody::http_refresh_keeps_transport_failure_phase
}

pub fn check_connection_source() {
    let reset = connection_source(IoSource::Reset);
    let aborted = connection_source(IoSource::Aborted);
    let not_connected = connection_source(IoSource::NotConnected);
    let broken_pipe = connection_source(IoSource::BrokenPipe);
    let other = connection_source(IoSource::Other);
    assert(reset && aborted && not_connected && broken_pipe && !other); // checks connection_source_rule as key-connection-source with signing_key_custody::check_connection_source in signing_key_custody::http_refresh_keeps_transport_failure_phase
}

pub fn check_request_failure() {
    let both = key_request_failure(true, true);
    let connection = key_request_failure(false, true);
    let other = key_request_failure(false, false);
    assert(both == Some(TransportCause::Timeout) && connection == Some(TransportCause::Connection) && other is None); // checks request_failure_rule as key-request-failure with signing_key_custody::check_request_failure in signing_key_custody::http_refresh_keeps_transport_failure_phase
}

pub fn check_endpoint_full() {
    let room = endpoint_full(0, 1);
    let full = endpoint_full(1, 1);
    let zero = endpoint_full(0, 0);
    assert(!room && full && zero); // checks endpoint_full_rule as key-endpoint-full with signing_key_custody::check_endpoint_full in signing_key_custody::endpoint_limit_retains_live_keys_then_recycles_expired_entries
}

pub fn check_endpoint_referenced() {
    let only_map = endpoint_referenced(1);
    let other_owner = endpoint_referenced(2);
    assert(!only_map && other_owner); // checks endpoint_referenced_rule as key-endpoint-referenced with signing_key_custody::check_endpoint_referenced in signing_key_custody::endpoint_limit_retains_live_keys_then_recycles_expired_entries
}

pub fn check_lost_refresh() {
    let missing = clear_lost_refresh(None);
    let newer = clear_lost_refresh(Some(false));
    let same = clear_lost_refresh(Some(true));
    assert(!missing && !newer && same); // checks lost_refresh_rule as key-lost-refresh with signing_key_custody::check_lost_refresh in signing_key_custody::lost_refresh_releases_the_endpoint_for_a_new_fetch
}

}

use cma_agent_manager::{
    oauth_attempt_sequence, oauth_cache_success, oauth_cached_error, oauth_exchange_expiry,
    oauth_form, oauth_interrupted_refresh, oauth_sampled_cache, oauth_sampled_failure,
    CachedTokenAction, ProducerTokenError,
};
use vstd::prelude::*;

verus! {

pub fn check_sampled_cache(rejected: bool, remaining: u128) {
    let plan = oauth_sampled_cache(rejected, remaining);
    let ghost claim = (plan is Evict) == rejected && (plan is Reuse) == (!rejected && remaining > 0)
        && (plan is Refresh) == (!rejected && remaining == 0);
    assert(claim); // checks oauth_sampled_cache_rule as oauth_sampled_cache_rule with oauth_application_client::check_sampled_cache in oauth_boundary::rejected_current_identity_refreshes_once
    let reuse = oauth_sampled_cache(false, 1);
    let refresh = oauth_sampled_cache(false, 0);
    let rejected = oauth_sampled_cache(true, 1);
    assert(reuse is Reuse && refresh is Refresh && rejected is Evict);
}

pub fn check_sampled_failure(remaining: Option<u128>) {
    let active = oauth_sampled_failure(remaining);
    assert(active == (remaining is Some && remaining->0 != 0)); // checks oauth_sampled_failure_rule as oauth_sampled_failure_rule with oauth_application_client::check_sampled_failure in oauth_boundary::exact_scope_and_token_response_edges
    let due = oauth_sampled_failure(Some(0));
    let pending = oauth_sampled_failure(Some(1));
    let missing = oauth_sampled_failure(None);
    assert(!due && pending && !missing);
}

pub fn check_attempts() {
    let attempts = oauth_attempt_sequence();
    assert(attempts[0] == 0 && attempts[1] == 1 && attempts[2] == 2); // checks oauth_attempt_sequence_rule as oauth_attempt_sequence_rule with oauth_application_client::check_attempts in oauth_boundary::exact_scope_and_token_response_edges
}

pub fn check_cache_success(value: u64) {
    let state = oauth_cache_success::<u64, u8>(value);
    assert(state.0 == Some(value) && state.1 is None); // checks oauth_cache_success_rule as oauth_cache_success_rule with oauth_application_client::check_cache_success in oauth_boundary::rejected_current_identity_refreshes_once
    let example = oauth_cache_success::<u64, u8>(3);
    assert(example == (Some(3u64), None::<u8>));
}

pub fn check_cached_error(error: u64) {
    let (delay, selected) = oauth_cached_error(error);
    assert(delay == 1 && selected == error); // checks oauth_cached_error_rule as oauth_cached_error_rule with oauth_application_client::check_cached_error in oauth_boundary::exact_scope_and_token_response_edges
    let failure = oauth_cached_error(3u64);
    assert(failure == (1u64, 3u64));
}

pub fn check_interrupted_refresh() {
    let (delay, error) = oauth_interrupted_refresh();
    let ghost observed = error;
    let ghost retry_signal = match observed {
        ProducerTokenError::Retryable(message) => message@ == "producer token refresh interrupted"@,
        ProducerTokenError::Invalid(_) => false,
    };
    assert(delay == 1 && retry_signal); // checks oauth_interrupted_refresh_rule as oauth_interrupted_refresh_rule with oauth_application_client::check_interrupted_refresh in oauth_boundary::interrupted_refresh_keeps_a_retryable_failure_until_its_deadline
}

pub fn check_form(id: &str, secret: &str, scope: Option<&str>, audience: Option<&str>) {
    let fields = oauth_form(id, secret, scope, audience);
    let ghost s = if scope is Some { 1int } else { 0int };
    let ghost a = if audience is Some { 1int } else { 0int };
    let ghost claim = fields@.len() == 3 + s + a && fields@[1].1 == id && fields@[2].1 == secret
        && (scope is Some ==> fields@[3] == ("scope", scope->0))
        && (audience is Some ==> fields@[3 + s] == ("audience", audience->0));
    assert(claim); // checks oauth_form_rule as oauth_form_rule with oauth_application_client::check_form in oauth_boundary::exact_scope_and_token_response_edges
    let mandatory = oauth_form("id", "secret", None, None);
    let audience_only = oauth_form("id", "secret", None, Some("a"));
    assert(mandatory@.len() == 3 && audience_only@.len() == 4 && audience_only@[3] == ("audience", "a"));
}

pub fn check_expiry(remaining: u128, sample: u64, ttl: u64) {
    let expiry = oauth_exchange_expiry(remaining, sample, ttl);
    let ghost claim = match expiry {
        None => remaining == 0 || sample as int + ttl as int > u64::MAX as int,
        Some(actual) => remaining > 0 && actual as int - ttl as int == sample as int,
    };
    assert(claim); // checks oauth_exchange_expiry_rule as oauth_exchange_expiry_rule with oauth_application_client::check_expiry in oauth_boundary::exact_scope_and_token_response_edges
    let valid = oauth_exchange_expiry(1, 100, 20);
    let due = oauth_exchange_expiry(0, 100, 20);
    let overflow = oauth_exchange_expiry(1, u64::MAX, 1);
    assert(valid == Some(120u64) && due is None && overflow is None);
}
}

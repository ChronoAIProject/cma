use cma_agent_manager::{
    cached_token_action, oauth_body_fits, oauth_failure_active, oauth_refresh_window_ms, oauth_retry_base_ms,
    oauth_retry_jitter_ms, oauth_status_refusal, oauth_token_valid, producer_failure, producer_scope_str,
    CachedTokenAction,
};
use cma_agent_manager::{ProducerScope, ProducerTokenError};
use vstd::prelude::*;

verus! {

pub fn check_exchange_failure(error: cma_agent_manager::OAuthExchangeFailure) {
    use cma_agent_manager::{oauth_exchange_failure, OAuthExchangeFailure};
    let (retryable, label) = oauth_exchange_failure(error);
    let transport = oauth_exchange_failure(OAuthExchangeFailure::Transport);
    let body_bound = oauth_exchange_failure(OAuthExchangeFailure::BodyTooLarge);
    let malformed = oauth_exchange_failure(OAuthExchangeFailure::MalformedResponse);
    let short = oauth_exchange_failure(OAuthExchangeFailure::LifetimeTooShort);
    assert(retryable == (error is Transport) && match error { OAuthExchangeFailure::Transport => label@ == "transport"@, OAuthExchangeFailure::BodyTooLarge => label@ == "response_too_large"@, OAuthExchangeFailure::MalformedResponse => label@ == "malformed_response"@, OAuthExchangeFailure::LifetimeTooShort => label@ == "lifetime_too_short"@ }); // checks oauth_exchange_failure_rule as oauth_exchange_failure_rule with oauth_client::check_exchange_failure in oauth_boundary::exact_scope_and_token_response_edges
    assert(transport.0 && transport.1@ == "transport"@);
    assert(!body_bound.0 && body_bound.1@ == "response_too_large"@);
    assert(!malformed.0 && malformed.1@ == "malformed_response"@);
    assert(!short.0 && short.1@ == "lifetime_too_short"@);
}

pub fn check_scope(scope: ProducerScope) {
    let selected = producer_scope_str(scope);
    let funding = producer_scope_str(ProducerScope::Funding);
    let usage = producer_scope_str(ProducerScope::Usage);
    proof {
        reveal_strlit("billing:sandbox:write");
        reveal_strlit("billing:sandbox-usage:write billing:sandbox-usage:read");
    }
    assert((selected@ == "billing:sandbox:write"@) == matches!(scope, ProducerScope::Funding)); // checks producer_scope_rule as producer_scope_rule with oauth_client::check_scope in oauth_boundary::exact_scope_and_token_response_edges
    assert(funding@ == "billing:sandbox:write"@);
    assert(usage@ == "billing:sandbox-usage:write billing:sandbox-usage:read"@);
}

pub fn check_failure(retryable: bool, detail: String) {
    let ghost expected = detail@;
    let error = producer_failure(retryable, detail);
    let temporary = producer_failure(true, "producer token endpoint_unavailable".to_string());
    let permanent = producer_failure(false, "producer token endpoint_rejected".to_string());
    proof {
        reveal_strlit("producer token endpoint_unavailable");
        reveal_strlit("producer token endpoint_rejected");
    }
    assert(matches!(error, ProducerTokenError::Retryable(_)) == retryable); // checks producer_failure_rule as producer_failure_rule with oauth_client::check_failure in oauth_boundary::temporary_failures_retry_until_the_third_exchange
    assert(match error {
        ProducerTokenError::Retryable(message) | ProducerTokenError::Invalid(message) => message@ == expected,
    });
    assert(match temporary {
        ProducerTokenError::Retryable(message) => message@ == "producer token endpoint_unavailable"@,
        _ => false,
    });
    assert(match permanent {
        ProducerTokenError::Invalid(message) => message@ == "producer token endpoint_rejected"@,
        _ => false,
    });
}

pub fn check_status(status: u16) {
    let refused = oauth_status_refusal(status);
    let non_token_success = oauth_status_refusal(201);
    let rate_limit = oauth_status_refusal(429);
    let last_server_failure = oauth_status_refusal(599);
    let after_server_range = oauth_status_refusal(600);
    let ok = oauth_status_refusal(200);
    assert(refused.is_none() == (status == 200)); // checks oauth_status_rule as oauth_status_rule with oauth_client::check_status in oauth_boundary::exact_scope_and_token_response_edges
    proof {
        reveal_strlit("endpoint_rejected");
        reveal_strlit("endpoint_unavailable");
    }
    assert(match refused {
        Some((retry, message)) => {
            &&& retry == (status == 429 || 500 <= status <= 599)
            &&& (retry ==> message@ == "endpoint_unavailable"@)
            &&& (!retry ==> message@ == "endpoint_rejected"@)
        }
        None => true,
    });
    assert(ok.is_none());
    assert(match non_token_success { Some((retry, message)) => !retry && message@ == "endpoint_rejected"@, None => false });
    assert(match rate_limit { Some((retry, message)) => retry && message@ == "endpoint_unavailable"@, None => false });
    assert(match last_server_failure { Some((retry, message)) => retry && message@ == "endpoint_unavailable"@, None => false });
    assert(match after_server_range { Some((retry, message)) => !retry && message@ == "endpoint_rejected"@, None => false });
}

pub fn check_body_size(read: usize, chunk: usize) {
    let fits = oauth_body_fits(read, chunk);
    let last_byte = oauth_body_fits(32_767, 1);
    let one_over = oauth_body_fits(32_768, 1);
    let overflow = oauth_body_fits(usize::MAX, 1);
    assert(fits == (chunk as int <= 32_768 - read as int)); // checks oauth_body_rule as oauth_body_rule with oauth_client::check_body_size in oauth_boundary::exact_scope_and_token_response_edges
    assert(last_byte && !one_over && !overflow);
}

pub fn check_token(kind: &[u8], token: &[u8], expires_in: u64) {
    let parsed = oauth_token_valid(kind, token, expires_in);
    let bearer: &[u8] = &[b'B', b'e', b'A', b'r', b'E', b'r'];
    let visible: &[u8] = &[b'!', b'~'];
    let valid = oauth_token_valid(bearer, visible, 31_536_000);
    let tab = oauth_token_valid(bearer, &[b'\t'], 1);
    let high = oauth_token_valid(bearer, visible, 31_536_001);
    let absent = oauth_token_valid(bearer, &[], 1);
    assert(parsed ==> kind.len() == 6 && 1 <= token.len() <= 16_384); // checks oauth_token_rule as oauth_token_rule with oauth_client::check_token in oauth_boundary::exact_scope_and_token_response_edges
    assert(parsed ==> forall|index: int| 0 <= index < token.len() ==> 33 <= #[trigger] token@[index] <= 126);
    assert(parsed ==> 1 <= expires_in <= 31_536_000);
    proof {
        assert forall|i: int| 0 <= i < 6 implies {
            let byte = #[trigger] bearer@[i] as int;
            let target = seq![98u8, 101, 97, 114, 101, 114];
            byte == target[i] || byte + 32 == target[i]
        } by {};
        assert forall|i: int| 0 <= i < 2 implies 33 <= #[trigger] visible@[i] <= 126 by {};
    }
    assert(valid && !tab && !high && !absent);
}

pub fn check_margin(lifetime: u64)
    requires 1 <= lifetime <= 31_536_000,
{
    let window = oauth_refresh_window_ms(lifetime);
    let one = oauth_refresh_window_ms(1);
    let up_to_five_minutes = oauth_refresh_window_ms(300);
    let longer = oauth_refresh_window_ms(301);
    let beyond_floor = oauth_refresh_window_ms(1501);
    assert(lifetime > 300 ==> lifetime as int * 1000 - window as int >= 300_000); // checks oauth_margin_rule as oauth_margin_rule with oauth_client::check_margin in oauth_boundary::short_token_refresh_preserves_the_fractional_margin
    assert(window > 0 && (window as int) < lifetime as int * 1000);
    assert(lifetime <= 300 ==> window as int == lifetime as int * 800);
    assert(one == 800 && up_to_five_minutes == 240_000);
    assert(longer == 1000 && beyond_floor == 1_200_800);
}

pub fn check_cache(rejected: bool, fresh: bool) {
    let action = cached_token_action(rejected, fresh);
    let usable = cached_token_action(false, true);
    let rejected_current = cached_token_action(true, true);
    let stale = cached_token_action(false, false);
    assert(matches!(action, CachedTokenAction::Evict) == rejected); // checks oauth_cache_rule as oauth_cache_rule with oauth_client::check_cache in oauth_boundary::rejected_current_identity_refreshes_once
    assert(matches!(action, CachedTokenAction::Reuse) == (!rejected && fresh));
    assert(matches!(usable, CachedTokenAction::Reuse));
    assert(matches!(rejected_current, CachedTokenAction::Evict));
    assert(matches!(stale, CachedTokenAction::Refresh));
}

pub fn check_retry_base(retryable: bool, attempt: usize) {
    let delay = oauth_retry_base_ms(retryable, attempt);
    let first = oauth_retry_base_ms(true, 0);
    let second = oauth_retry_base_ms(true, 1);
    let third = oauth_retry_base_ms(true, 2);
    let permanent = oauth_retry_base_ms(false, 0);
    assert(delay.is_some() == (retryable && attempt <= 1)); // checks oauth_retry_rule as oauth_retry_rule with oauth_client::check_retry_base in oauth_boundary::temporary_failures_retry_until_the_third_exchange
    assert(first == Some(100) && second == Some(200));
    assert(third.is_none() && permanent.is_none());
}

pub fn check_retry_jitter(base: u64, random: u8)
    requires base == 100 || base == 200,
{
    let delay = oauth_retry_jitter_ms(base, random);
    let upper = oauth_retry_jitter_ms(100, 49);
    let reset = oauth_retry_jitter_ms(200, 50);
    assert(delay as int - base as int == random as int % 50); // checks oauth_retry_jitter_rule as oauth_retry_jitter_rule with oauth_client::check_retry_jitter in oauth_boundary::temporary_failures_retry_until_the_third_exchange
    assert(upper == 149 && reset == 200);
}

pub fn check_failure_window(has_failure: bool, retry_due: bool) {
    let active = oauth_failure_active(has_failure, retry_due);
    let cooling = oauth_failure_active(true, false);
    let due = oauth_failure_active(true, true);
    let empty = oauth_failure_active(false, false);
    assert(active == (has_failure && !retry_due)); // checks oauth_failure_active_rule as oauth_failure_active_rule with oauth_client::check_failure_window in oauth_boundary::temporary_failures_retry_until_the_third_exchange
    assert(cooling && !due && !empty);
}

}

//! Producer token response, refresh, and retry rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("producer_oauth_decision_spec.rs");

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProducerScope {
    Funding,
    Usage,
}

// Rule — Request the exact billing permissions for the selected producer.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures producer_scope_rule(scope, value)))]
pub fn producer_scope_str(scope: ProducerScope) -> &'static str {
    match scope {
        ProducerScope::Funding => "billing:sandbox:write",
        ProducerScope::Usage => "billing:sandbox-usage:write billing:sandbox-usage:read",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProducerTokenError {
    #[cfg_attr(not(verus_keep_ghost), error("{0}"))]
    Retryable(String),
    #[cfg_attr(not(verus_keep_ghost), error("{0}"))]
    Invalid(String),
}

// Rule — Preserve the classified failure kind and its sanitized detail.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures producer_failure_rule(retryable, detail@, error)))]
pub fn producer_failure(retryable: bool, detail: String) -> ProducerTokenError {
    if retryable {
        ProducerTokenError::Retryable(detail)
    } else {
        ProducerTokenError::Invalid(detail)
    }
}

// RFC 6749 §5.1: 200 token response. RFC 6585 §4: 429. RFC 9110 §15.6: server errors are 5xx.
// Rule — Only HTTP 200 carries a token. Rate limiting and server failures can be retried.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures oauth_status_rule(status, refusal)))]
pub fn oauth_status_refusal(status: u16) -> Option<(bool, &'static str)> {
    match status {
        200 => None,
        429 | 500..=599 => Some((true, "endpoint_unavailable")),
        _ => Some((false, "endpoint_rejected")),
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OAuthExchangeFailure {
    Transport,
    BodyTooLarge,
    MalformedResponse,
    LifetimeTooShort,
}

// Rule — Transport errors permit retry. Body size, malformed response and short lifetime are invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(classification => ensures oauth_exchange_failure_rule(error, classification)))]
pub fn oauth_exchange_failure(error: OAuthExchangeFailure) -> (bool, &'static str) {
    match error {
        OAuthExchangeFailure::Transport => (true, "transport"),
        OAuthExchangeFailure::BodyTooLarge => (false, "response_too_large"),
        OAuthExchangeFailure::MalformedResponse => (false, "malformed_response"),
        OAuthExchangeFailure::LifetimeTooShort => (false, "lifetime_too_short"),
    }
}

// Rule — A newly read chunk must fit within the cumulative 32 KiB response cap.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures oauth_body_rule(read, chunk, fits)))]
pub fn oauth_body_fits(read: usize, chunk: usize) -> bool {
    read <= 32_768 && chunk <= 32_768 - read
}

// Rule — Accept only Bearer with ASCII case folding, a bounded lifetime and visible ASCII token bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures oauth_token_rule(kind@, token@, expires_in, valid)))]
pub fn oauth_token_valid(kind: &[u8], token: &[u8], expires_in: u64) -> bool {
    if kind.len() != 6
        || !(kind[0] == b'b' || kind[0] == b'B')
        || !(kind[1] == b'e' || kind[1] == b'E')
        || !(kind[2] == b'a' || kind[2] == b'A')
        || !(kind[3] == b'r' || kind[3] == b'R')
        || !(kind[4] == b'e' || kind[4] == b'E')
        || !(kind[5] == b'r' || kind[5] == b'R')
        || !matches!(expires_in, 1..=31_536_000)
        || token.is_empty()
        || token.len() > 16_384
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= token.len(),
            bearer_name(kind@),
            1 <= expires_in <= 31_536_000,
            1 <= token.len() <= 16_384,
            forall|i: int| 0 <= i < index ==> 33 <= #[trigger] token@[i] <= 126,
        decreases token.len() - index
    ))]
    while index < token.len() {
        if !matches!(token[index], 33..=126) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Subtract the larger of 20% and five minutes from long lifetimes. Short lifetimes reserve 20%.
#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    requires 1 <= expires_in <= 31_536_000,
    ensures oauth_margin_rule(expires_in, window),
))]
pub fn oauth_refresh_window_ms(expires_in: u64) -> u64 {
    let proportional = expires_in * 200;
    let margin = if expires_in > 300 && proportional < 300_000 {
        300_000
    } else {
        proportional
    };
    expires_in * 1000 - margin
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CachedTokenAction {
    Reuse,
    Evict,
    Refresh,
}

// Rule — A rejection applies only to the current token identity and invalidates it even while fresh.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures oauth_cache_rule(rejected, fresh, action)))]
pub fn cached_token_action(rejected: bool, fresh: bool) -> CachedTokenAction {
    if rejected {
        CachedTokenAction::Evict
    } else if fresh {
        CachedTokenAction::Reuse
    } else {
        CachedTokenAction::Refresh
    }
}

// Rule — A cached failure throttles refreshes until its retry time is reached.
#[cfg_attr(verus_keep_ghost, verus_spec(active =>
    ensures oauth_failure_active_rule(has_failure, retry_due, active),
))]
pub fn oauth_failure_active(has_failure: bool, retry_due: bool) -> bool {
    has_failure && !retry_due
}

// Rule — Permit at most two retries for a temporary failure with 100 and 200 ms base delays.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures oauth_retry_rule(retryable, attempt, delay)))]
pub fn oauth_retry_base_ms(retryable: bool, attempt: usize) -> Option<u64> {
    if !retryable {
        return None;
    }
    match attempt {
        0 => Some(100),
        1 => Some(200),
        _ => None,
    }
}

// Rule — Stagger replica retries by adding zero through forty-nine milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(delay =>
    requires base == 100 || base == 200,
    ensures oauth_retry_jitter_rule(base, random, delay),
))]
pub fn oauth_retry_jitter_ms(base: u64, random: u8) -> u64 {
    base + u64::from(random) % 50
}

// Rule — Prefer an exact rejection over reuse, and reuse only while a positive window remains.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures oauth_sampled_cache_rule(rejected, remaining_ns, action)))]
pub fn oauth_sampled_cache(rejected: bool, remaining_ns: u128) -> CachedTokenAction {
    cached_token_action(rejected, remaining_ns != 0)
}

// Rule — A failure can be reused only before its retry deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures oauth_sampled_failure_rule(remaining_ns, active)))]
pub fn oauth_sampled_failure(remaining_ns: Option<u128>) -> bool {
    match remaining_ns {
        Some(wait) => oauth_failure_active(true, wait == 0),
        None => false,
    }
}

// Rule — Attempt the exchange three times at most, starting with attempt zero.
#[cfg_attr(verus_keep_ghost, verus_spec(attempts => ensures oauth_attempt_sequence_rule(attempts)))]
pub fn oauth_attempt_sequence() -> [usize; 3] {
    [0, 1, 2]
}

// Rule — Install token success together with clearing every cached failure.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures oauth_cache_success_rule(token, state)))]
pub fn oauth_cache_success<T, E>(token: T) -> (Option<T>, Option<E>) {
    (Some(token), None)
}

// Rule — Cache an interrupted refresh as retryable for one second.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures oauth_interrupted_refresh_rule(plan)))]
pub fn oauth_interrupted_refresh() -> (u64, ProducerTokenError) {
    (
        1,
        ProducerTokenError::Retryable("producer token refresh interrupted".to_owned()),
    )
}

// Rule — Preserve the classified exchange failure for one second after its final attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures oauth_cached_error_rule(error, plan)))]
pub fn oauth_cached_error<E>(error: E) -> (u64, E) {
    (1, error)
}

// Rule — Keep the mandatory OAuth fields in order, then include each optional field only when supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures oauth_form_rule(client_id, secret, scope, audience, form@)))]
pub fn oauth_form<'a>(
    client_id: &'a str,
    secret: &'a str,
    scope: Option<&'a str>,
    audience: Option<&'a str>,
) -> Vec<(&'static str, &'a str)> {
    let mut form = Vec::new();
    form.push(("grant_type", "client_credentials"));
    form.push(("client_id", client_id));
    form.push(("client_secret", secret));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost mandatory = seq![("grant_type", "client_credentials"),
            ("client_id", client_id), ("client_secret", secret)];
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(form@ =~= mandatory); }
    if let Some(scope) = scope {
        form.push(("scope", scope));
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost scope_fields = match scope {
            Some(value) => seq![("scope", value)],
            None => Seq::empty(),
        };
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(form@ =~= mandatory + scope_fields); }
    if let Some(audience) = audience {
        form.push(("audience", audience));
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let audience_fields = match audience {
            Some(value) => seq![("audience", value)],
            None => Seq::empty(),
        };
        assert(form@ =~= mandatory + scope_fields + audience_fields);
    }
    form
}

// Rule — Return the exact wall-clock expiry only while the refresh window is open and addition fits.
#[cfg_attr(verus_keep_ghost, verus_spec(expiry => ensures oauth_exchange_expiry_rule(remaining_ns, wall_start, expires_in, expiry)))]
pub fn oauth_exchange_expiry(remaining_ns: u128, wall_start: u64, expires_in: u64) -> Option<u64> {
    if remaining_ns == 0 {
        None
    } else {
        wall_start.checked_add(expires_in)
    }
}

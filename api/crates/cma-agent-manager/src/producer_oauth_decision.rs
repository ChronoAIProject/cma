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

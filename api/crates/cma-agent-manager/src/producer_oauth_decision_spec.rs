verus! {

pub open spec fn oauth_exchange_failure_rule(
    error: OAuthExchangeFailure, classification: (bool, &str),
) -> bool {
    &&& classification.0 == (error is Transport)
    &&& classification.1@ == match error {
        OAuthExchangeFailure::Transport => "transport"@,
        OAuthExchangeFailure::BodyTooLarge => "response_too_large"@,
        OAuthExchangeFailure::MalformedResponse => "malformed_response"@,
        OAuthExchangeFailure::LifetimeTooShort => "lifetime_too_short"@,
    }
}

pub open spec fn producer_scope_rule(scope: ProducerScope, value: &str) -> bool {
    (matches!(scope, ProducerScope::Funding) && value@ == "billing:sandbox:write"@)
        || (matches!(scope, ProducerScope::Usage)
            && value@ == "billing:sandbox-usage:write billing:sandbox-usage:read"@)
}

pub open spec fn producer_failure_rule(retryable: bool, detail: Seq<char>, error: ProducerTokenError) -> bool {
    match error {
        ProducerTokenError::Retryable(message) => retryable && message@ == detail,
        ProducerTokenError::Invalid(message) => !retryable && message@ == detail,
    }
}

pub open spec fn oauth_status_rule(status: u16, refusal: Option<(bool, &str)>) -> bool {
    let temporary = status == 429 || 500 <= status <= 599;
    match refusal {
        None => status == 200,
        Some((retry, category)) => status != 200 && retry == temporary
            && (temporary ==> category@ == "endpoint_unavailable"@)
            && (!temporary ==> category@ == "endpoint_rejected"@),
    }
}

pub open spec fn oauth_body_rule(read: usize, chunk: usize, fits: bool) -> bool {
    fits == (read as int + chunk as int <= 32_768)
}

pub open spec fn bearer_name(kind: Seq<u8>) -> bool {
    kind.len() == 6 && {
        let folded = seq![98u8, 101, 97, 114, 101, 114];
        forall|i: int| 0 <= i < 6 ==> {
            let c = #[trigger] kind[i] as int;
            c == folded[i] || c + 32 == folded[i]
        }
    }
}

pub open spec fn oauth_token_rule(kind: Seq<u8>, token: Seq<u8>, expires_in: u64, valid: bool) -> bool {
    valid == (bearer_name(kind)
        && 1 <= expires_in <= 31_536_000
        && 1 <= token.len() <= 16_384
        && (forall|i: int| 0 <= i < token.len() ==> 33 <= #[trigger] token[i] <= 126))
}

pub open spec fn oauth_margin_rule(expires_in: u64, window: u64) -> bool {
    let lifetime = expires_in as int * 1000;
    let fifth_ms = lifetime / 5;
    let margin = lifetime - window as int;
    window > 0 && margin >= fifth_ms
        && (expires_in > 300 ==> margin >= 300_000)
        && (margin == fifth_ms || (expires_in > 300 && margin == 300_000))
}

pub open spec fn oauth_cache_rule(rejected: bool, fresh: bool, action: CachedTokenAction) -> bool {
    (matches!(action, CachedTokenAction::Evict) == rejected)
        && (matches!(action, CachedTokenAction::Reuse) == (!rejected && fresh))
}

pub open spec fn oauth_failure_active_rule(has_failure: bool, retry_due: bool, active: bool) -> bool {
    active == (has_failure && !retry_due)
}

pub open spec fn oauth_retry_rule(retryable: bool, attempt: usize, delay: Option<u64>) -> bool {
    let permitted = retryable && attempt < 2;
    match delay {
        Some(wait) => permitted && wait as int == 100 * (attempt as int + 1),
        None => !permitted,
    }
}

pub open spec fn oauth_retry_jitter_rule(base: u64, random: u8, delay: u64) -> bool {
    base <= delay && delay as int - base as int == random as int % 50
}

pub open spec fn oauth_sampled_cache_rule(rejected: bool, remaining_ns: u128, action: CachedTokenAction) -> bool {
    oauth_cache_rule(rejected, remaining_ns > 0, action)
}

pub open spec fn oauth_sampled_failure_rule(remaining_ns: Option<u128>, active: bool) -> bool {
    active == (remaining_ns is Some && remaining_ns->0 > 0)
}

pub open spec fn oauth_attempt_sequence_rule(attempts: [usize; 3]) -> bool {
    attempts@ == seq![0usize, 1, 2]
}

pub open spec fn oauth_cache_success_rule<T, E>(token: T, state: (Option<T>, Option<E>)) -> bool {
    state.0 == Some(token) && state.1 is None
}

pub open spec fn oauth_interrupted_refresh_rule(plan: (u64, ProducerTokenError)) -> bool {
    plan.0 == 1 && match plan.1 {
        ProducerTokenError::Retryable(message) => message@ == "producer token refresh interrupted"@,
        ProducerTokenError::Invalid(_) => false,
    }
}

pub open spec fn oauth_cached_error_rule<E>(error: E, plan: (u64, E)) -> bool {
    plan.0 == 1 && plan.1 == error
}

pub open spec fn oauth_form_rule(
    id: &str, secret: &str, scope: Option<&str>, audience: Option<&str>,
    form: Seq<(&str, &str)>,
) -> bool {
    let s = if scope is Some { seq![("scope", scope->0)] } else { Seq::empty() };
    let a = if audience is Some { seq![("audience", audience->0)] } else { Seq::empty() };
    form == seq![("grant_type", "client_credentials"), ("client_id", id), ("client_secret", secret)] + s + a
}

pub open spec fn oauth_exchange_expiry_rule(remaining_ns: u128, wall_start: u64, expires_in: u64, expiry: Option<u64>) -> bool {
    let sum = wall_start as int + expires_in as int;
    match expiry {
        None => remaining_ns == 0 || sum > u64::MAX as int,
        Some(result) => remaining_ns > 0 && result as int == sum,
    }
}

}

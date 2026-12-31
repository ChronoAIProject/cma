verus! {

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

}

verus! {

pub open spec fn pool_retry_jitter_rule(jitter: PoolRetryJitter, counter: u64, delay: u64) -> bool {
    let word_size = (u64::MAX as int) + 1;
    &&& (jitter is First ==> delay == 100 + ((counter as int * 137) % word_size) % 300)
    &&& (jitter is Second ==> delay == 250 + ((counter as int * 251) % word_size) % 500)
}

pub open spec fn pool_retry_delay_rule(attempt: usize, result: PoolRetryDelay) -> bool {
    &&& (result is Immediate <==> attempt == 0)
    &&& (attempt == 1 ==> result == PoolRetryDelay::Jitter(PoolRetryJitter::First))
    &&& (attempt == 2 ==> result == PoolRetryDelay::Jitter(PoolRetryJitter::Second))
    &&& (attempt >= 3 ==> (result matches PoolRetryDelay::Standard(offset)
        && offset as int + 2 == attempt as int))
}

pub open spec fn pool_retry_allowed_rule(
    attempt: usize, attempt_limit: usize, retryable: bool, result: bool,
) -> bool {
    result <==> (retryable && attempt as int + 1 < attempt_limit as int)
}

}

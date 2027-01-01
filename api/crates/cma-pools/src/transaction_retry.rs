//! Attempt limits and early backoff for warm pool transactions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transaction_retry_spec.rs");

/// The two bounded microsecond delays before the standard backoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolRetryJitter {
    First,
    Second,
}

impl PoolRetryJitter {
    /// Convert one sample from the shared counter into the exact delay in microseconds.
    #[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures pool_retry_jitter_rule(self, counter, delay)))]
    pub fn micros(self, counter: u64) -> u64 {
        match self {
            Self::First => 100 + counter.wrapping_mul(137) % 300,
            Self::Second => 250 + counter.wrapping_mul(251) % 500,
        }
    }
}

/// Where to obtain the delay after a zero-based attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolRetryDelay {
    Immediate,
    Jitter(PoolRetryJitter),
    Standard(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_retry_delay_rule(attempt, result),
))]
pub fn pool_retry_delay(attempt: usize) -> PoolRetryDelay {
    match attempt {
        0 => PoolRetryDelay::Immediate,
        1 => PoolRetryDelay::Jitter(PoolRetryJitter::First),
        2 => PoolRetryDelay::Jitter(PoolRetryJitter::Second),
        _ => PoolRetryDelay::Standard(attempt - 2),
    }
}

/// Neither a terminal result nor exhausted attempts allow a new transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_retry_allowed_rule(attempt, attempt_limit, retryable, result),
))]
pub fn pool_retry_allowed(attempt: usize, attempt_limit: usize, retryable: bool) -> bool {
    retryable && attempt < attempt_limit.saturating_sub(1)
}

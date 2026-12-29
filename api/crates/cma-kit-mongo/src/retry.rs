//! Bounded delays for operations eligible to retry after contention.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

pub(crate) mod rules;
use rules::{retry_base_millis, retry_delay_millis, Jitter};

/// Delay with the low four bits of the seed rotated by the attempt number.
// formal: core — Select a bounded delay from the retry attempt and jitter word. | retry::rules::retry_delay_millis
pub fn contention_delay(attempt: usize, seed: u64) -> Duration {
    Duration::from_millis(retry_delay_millis(
        attempt,
        Jitter::RotatedRandom(seed.rotate_left(attempt as u32)),
    ))
}

/// Draw and wait for a fresh delay on each retry. Attempt zero does neither.
// formal: core — Skip randomness and sleeping on the initial attempt. | Tokio and UUID supply the effects and the retry core decides the duration. | retry::rules::retry_base_millis
pub async fn contention_backoff(attempt: usize) {
    if retry_base_millis(attempt).is_some() {
        let seed = uuid::Uuid::new_v4().as_u128() as u64;
        tokio::time::sleep(contention_delay(attempt, seed)).await;
    }
}

/// Delay with a rotating eight-value jitter counter. Attempt zero does not
/// advance the counter.
// formal: core — Skip the initial attempt and apply bounded counter jitter to retries. | The atomic counter supplies exactly one word for each retry. | retry::rules::retry_delay_millis
pub fn transient_retry_delay(attempt: usize) -> Duration {
    static JITTER: AtomicU64 = AtomicU64::new(0);
    if retry_base_millis(attempt).is_some() {
        let jitter = JITTER.fetch_add(1, Ordering::Relaxed);
        Duration::from_millis(retry_delay_millis(attempt, Jitter::Counter(jitter)))
    } else {
        Duration::ZERO
    }
}

use cma_pools::transaction_retry::{
    pool_retry_allowed, pool_retry_delay, PoolRetryDelay, PoolRetryJitter,
};

#[test]
fn pool_transaction_retry_keeps_exact_delays_and_limits() {
    use PoolRetryDelay::{Immediate, Jitter, Standard};
    use PoolRetryJitter::{First, Second};

    assert_eq!(pool_retry_delay(0), Immediate);
    assert_eq!(pool_retry_delay(1), Jitter(First));
    assert_eq!(pool_retry_delay(2), Jitter(Second));
    assert_eq!(pool_retry_delay(3), Standard(1));
    assert_eq!(pool_retry_delay(4), Standard(2));
    assert_eq!(pool_retry_delay(usize::MAX), Standard(usize::MAX - 2));

    assert_eq!(First.micros(0), 100);
    assert_eq!(Second.micros(0), 250);
    assert_eq!(First.micros(1), 237);
    assert_eq!(Second.micros(1), 501);
    assert_eq!(First.micros(u64::MAX), 279);
    assert_eq!(Second.micros(u64::MAX), 615);

    assert!(pool_retry_allowed(6, 8, true));
    assert!(!pool_retry_allowed(7, 8, true));
    assert!(!pool_retry_allowed(0, 8, false));
    assert!(!pool_retry_allowed(0, 0, true));
    assert!(!pool_retry_allowed(usize::MAX, usize::MAX, true));
}

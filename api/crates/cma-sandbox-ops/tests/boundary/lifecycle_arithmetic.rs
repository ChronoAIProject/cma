use cma_sandbox_ops::lifecycle_failure::{LifecycleAttempt, Phase};
use cma_sandbox_ops::operation_rules::*;

#[test]
fn local_attempt_identity_rule() {
    assert_eq!(local_attempt_identity(0, 7), 7);
    assert_eq!(local_attempt_identity(1, 7), 18_446_744_073_709_551_623);
    assert_eq!(
        local_attempt_identity(u32::MAX, u64::MAX),
        (1u128 << 96) - 1
    );

    let first = LifecycleAttempt::new(Phase::Execution, None);
    let second = LifecycleAttempt::new(Phase::Execution, None);
    assert_eq!(first.id().as_u128() >> 64, u128::from(std::process::id()));
    assert_eq!(second.id().as_u128() >> 64, u128::from(std::process::id()));
    assert_ne!(first.id().as_u128() as u64, second.id().as_u128() as u64);
}

#[test]
fn lifecycle_continuation_rule() {
    let attempt = LifecycleAttempt::new(Phase::Execution, None);
    for (input, accepted) in [(0, 0), (5, 5), (6, 6), (7, 6), (u8::MAX, 6)] {
        attempt.continuation(input);
        assert_eq!(attempt.correlation().2, accepted);
    }
}

#[test]
fn diagnostic_key_prefix_rule() {
    let exact = b"0123456789abcdef0123456789abcdef";
    assert_eq!(diagnostic_key_prefix(exact), Some(exact.as_slice()));
    assert_eq!(
        diagnostic_key_prefix(b"0123456789abcdef0123456789abcdef-tail"),
        Some(exact.as_slice())
    );
    assert_eq!(
        diagnostic_key_prefix(b"0123456789abcdef0123456789abcde"),
        None
    );
}

#[tokio::test(start_paused = true)]
async fn lifecycle_elapsed_ms_rule() {
    assert_eq!(lifecycle_elapsed_ms(u128::from(u64::MAX) - 1), u64::MAX - 1);
    assert_eq!(lifecycle_elapsed_ms(u128::from(u64::MAX)), u64::MAX);
    assert_eq!(lifecycle_elapsed_ms(u128::from(u64::MAX) + 1), u64::MAX);

    let attempt = LifecycleAttempt::new(Phase::Discovery, None);
    assert_eq!(attempt.elapsed_ms(), 0);
    tokio::time::advance(std::time::Duration::from_millis(17)).await;
    assert_eq!(attempt.elapsed_ms(), 17);
}

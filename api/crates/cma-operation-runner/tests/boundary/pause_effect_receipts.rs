use cma_operation_runner::fenced_timeout::{
    pause_effect_receipts::{pause_settle_funding, pause_verify_suspended, PauseVerificationError},
    PhaseBError,
};

#[test]
fn provider_verification_keeps_the_original_runtime_home_and_refusal() {
    let verify = pause_verify_suspended::<&str, &str, u64, ()>;
    let runtime = "recorded runtime";
    let home = "attached Home";
    assert_eq!(verify(Ok(()), runtime, home, 17), Ok((runtime, home)));
    for (error, expected) in [
        (PauseVerificationError::StaleFence, PhaseBError::CustodyLost),
        (
            PauseVerificationError::Unavailable,
            PhaseBError::RetryAfter(17),
        ),
        (
            PauseVerificationError::InputAuthorityUnavailable,
            PhaseBError::RetryAfter(17),
        ),
        (
            PauseVerificationError::NativeClaimNotReady,
            PhaseBError::RetryAfter(17),
        ),
        (
            PauseVerificationError::TransactionCleanupCapacityExhausted,
            PhaseBError::RetryAfter(17),
        ),
        (PauseVerificationError::Rejected, PhaseBError::Fatal),
        (PauseVerificationError::AccessRevoked, PhaseBError::Fatal),
        (PauseVerificationError::AtCapacity, PhaseBError::Fatal),
    ] {
        assert_eq!(verify(Err(error), runtime, home, 17), Err(expected));
    }
}

#[test]
fn funding_settlement_preserves_success_and_retries_distinct_errors() {
    let settle = pause_settle_funding::<&str, u64, ()>;
    assert_eq!(settle(Ok(()), 17), Ok(()));
    assert_eq!(
        settle(Err("ledger unavailable"), 17),
        Err(PhaseBError::RetryAfter(17))
    );
    assert_eq!(
        settle(Err("funding receipt mismatch"), 21),
        Err(PhaseBError::RetryAfter(21))
    );
}

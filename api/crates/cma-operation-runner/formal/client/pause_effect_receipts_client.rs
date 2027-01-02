use cma_operation_runner::fenced_timeout::{
    pause_effect_receipts::{pause_settle_funding, pause_verify_suspended, PauseVerificationError},
    PhaseBError,
};
use vstd::prelude::*;

verus! {

pub fn check_pause_verify_suspended(runtime: u64, home: u64, delay: u64)
    requires runtime != home,
{
    let exact = pause_verify_suspended::<u64, u64, u64, u64>(Ok(()), runtime, home, delay);
    let stale = pause_verify_suspended::<u64, u64, u64, u64>(
        Err(PauseVerificationError::StaleFence), runtime, home, delay,
    );
    let unavailable = pause_verify_suspended::<u64, u64, u64, u64>(
        Err(PauseVerificationError::InputAuthorityUnavailable), runtime, home, delay,
    );
    let fatal = pause_verify_suspended::<u64, u64, u64, u64>(
        Err(PauseVerificationError::Rejected), runtime, home, delay,
    );
    let ghost expected = exact == Ok((runtime, home)) && stale == Err(PhaseBError::CustodyLost)
        && unavailable == Err(PhaseBError::RetryAfter(delay)) && fatal == Err(PhaseBError::Fatal);
    assert(expected); // checks pause_verify_suspended_result with pause_effect_receipts_client::check_pause_verify_suspended in pause_effect_receipts::provider_verification_keeps_the_original_runtime_home_and_refusal
}

pub fn check_pause_settle_funding(error: u64, other: u64, delay: u64)
    requires error != other,
{
    let settled = pause_settle_funding::<u64, u64, u64>(Ok(()), delay);
    let first = pause_settle_funding::<u64, u64, u64>(Err(error), delay);
    let second = pause_settle_funding::<u64, u64, u64>(Err(other), delay);
    let ghost expected = settled == Ok(()) && first == Err(PhaseBError::RetryAfter(delay))
        && second == Err(PhaseBError::RetryAfter(delay));
    assert(expected); // checks pause_settle_funding_result with pause_effect_receipts_client::check_pause_settle_funding in pause_effect_receipts::funding_settlement_preserves_success_and_retries_distinct_errors
}

}

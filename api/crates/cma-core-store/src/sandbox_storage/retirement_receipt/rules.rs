//! Retry budget and result order for retirement receipt reads.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TRANSACTION_ATTEMPTS: usize = 5;

/// Rule — Read up to five times and use the zero-based attempt number for backoff.
#[cfg_attr(verus_keep_ghost, verus_spec(attempts => ensures retirement_receipt_attempts_rule(attempts)))]
pub fn retirement_receipt_attempts() -> [usize; TRANSACTION_ATTEMPTS] {
    [0, 1, 2, 3, 4]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementReceiptStep<T, E> {
    ReadAgain,
    Found(T),
    Refuse(E),
}

/// Rule — Stop at the first receipt or store error and retry only on absence.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_receipt_step_rule(observed, step)))]
pub fn retirement_receipt_step<T, E>(
    observed: Result<Option<T>, E>,
) -> RetirementReceiptStep<T, E> {
    match observed {
        Ok(None) => RetirementReceiptStep::ReadAgain,
        Ok(Some(row)) => RetirementReceiptStep::Found(row),
        Err(error) => RetirementReceiptStep::Refuse(error),
    }
}

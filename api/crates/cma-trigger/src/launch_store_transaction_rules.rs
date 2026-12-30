//! Outcome of reading back an ambiguous Launch commit.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_store_transaction_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchReconciliationError<E, D> {
    Readback(E),
    Wait { reason: D, ambiguous: D },
}

// Rule — A completed readback keeps its value or domain refusal. A wait
// failure keeps its reason and the original ambiguous commit detail.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_reconciliation_result(readback, ambiguous, r)))]
pub fn settle_launch_reconciliation<T, E, D>(
    readback: Result<Result<T, E>, D>,
    ambiguous: D,
) -> Result<T, LaunchReconciliationError<E, D>> {
    match readback {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(refusal)) => Err(LaunchReconciliationError::Readback(refusal)),
        Err(reason) => Err(LaunchReconciliationError::Wait { reason, ambiguous }),
    }
}

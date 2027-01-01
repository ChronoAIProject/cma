#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReuseQuiescenceError<S, E> {
    Driver(E),
    PendingSetup { status: S },
}

/// Preserve the storage failure or bar quiescence with the current status while setup is pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reuse_quiescence_result_rule(current_status, pending, result)))]
pub fn require_reuse_quiescence<S, E>(
    current_status: S,
    pending: Result<bool, E>,
) -> Result<(), ReuseQuiescenceError<S, E>> {
    match pending {
        Err(error) => Err(ReuseQuiescenceError::Driver(error)),
        Ok(true) => Err(ReuseQuiescenceError::PendingSetup {
            status: current_status,
        }),
        Ok(false) => Ok(()),
    }
}

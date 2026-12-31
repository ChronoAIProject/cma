//! Retry disposition for original runtime quiescence errors.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_quiescence_error_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuiescenceProviderFailure {
    NativeClaimNotReady,
    RuntimeStartupHold,
    Unavailable,
    RuntimeCapacity,
    TransactionCleanupCapacityExhausted,
    AtCapacity,
    InputAuthorityUnavailable,
    PromptNotWritten,
    RuntimeLedgerHold,
    Other,
}

// Rule — Only the nine existing provider availability and capacity failures remain transient during original runtime quiescence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quiescence_provider_transient_rule(failure, result)))]
pub fn quiescence_provider_transient(failure: QuiescenceProviderFailure) -> bool {
    !matches!(failure, QuiescenceProviderFailure::Other)
}

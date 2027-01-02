//! Refusals after the retained recovery adapter has returned an error.

use crate::review_rules::{RecoveryFailure, recovery_failure};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_recovery_error_spec.rs");

/// Rule — Only the five recorded adapter kinds are temporary. The other errors
/// change authority or refuse provider evidence, depending on the read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    adapter_recovery_failure_result(kind, history, result),
))]
pub fn adapter_recovery_failure(kind: &str, history: bool) -> RecoveryFailure {
    recovery_failure(
        kind == "RuntimeStartupHold"
            || kind == "Unavailable"
            || kind == "RuntimeCapacity"
            || kind == "TransactionCleanupCapacityExhausted"
            || kind == "AtCapacity",
        history,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspendedRecoveryError {
    Unavailable(&'static str),
    InvalidTransaction(&'static str),
}

/// Rule — Suspended recovery retries unavailable evidence, and all other
/// recovery failures keep their original invalid-transaction diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    suspended_recovery_store_error_result(failure, result),
))]
pub fn suspended_recovery_store_error(failure: RecoveryFailure) -> SuspendedRecoveryError {
    match failure {
        RecoveryFailure::EvidenceUnavailable => {
            SuspendedRecoveryError::Unavailable("suspended native recovery evidence is unavailable")
        }
        RecoveryFailure::AuthorityChanged | RecoveryFailure::ProviderEvidenceRefused => {
            SuspendedRecoveryError::InvalidTransaction(
                "suspended native recovery evidence was refused",
            )
        }
    }
}

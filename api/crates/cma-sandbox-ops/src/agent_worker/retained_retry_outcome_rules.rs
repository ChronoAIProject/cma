#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_retry_outcome_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedRetryFailure<E> {
    StoreConflict,
    AttachmentRetry { current: bool, error: E },
    Other(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedRetryOutcome<E> {
    Skip,
    RecordRuntimeUnavailable,
    Propagate(E),
}

/// Rule — A Store conflict skips this attempt. An attachment retry is recorded only
/// under current ownership. Every other error retains its original payload.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures retained_retry_outcome_rule(failure, outcome)))]
pub fn retained_retry_outcome<E>(failure: RetainedRetryFailure<E>) -> RetainedRetryOutcome<E> {
    match failure {
        RetainedRetryFailure::StoreConflict => RetainedRetryOutcome::Skip,
        RetainedRetryFailure::AttachmentRetry { current: true, .. } => {
            RetainedRetryOutcome::RecordRuntimeUnavailable
        }
        RetainedRetryFailure::AttachmentRetry {
            current: false,
            error,
        }
        | RetainedRetryFailure::Other(error) => RetainedRetryOutcome::Propagate(error),
    }
}

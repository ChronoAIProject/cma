use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::WorkspaceStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_retry_delay_rule(attempt, result)))]
pub fn admission_retry_delay(attempt: usize) -> Option<u64> {
    if attempt == 0 {
        None
    } else if attempt >= 6 {
        Some(32)
    } else {
        let exponent = (attempt - 1) as u32;
        let millis = 1u64 << exponent;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(
                (exponent == 0 ==> millis == 1u64) &&
                (exponent == 1 ==> millis == 2u64) &&
                (exponent == 2 ==> millis == 4u64) &&
                (exponent == 3 ==> millis == 8u64) &&
                (exponent == 4 ==> millis == 16u64)
            ) by (bit_vector) requires millis == 1u64 << exponent;
        }
        Some(millis)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_retry_detail_rule(last, result)))]
pub fn admission_retry_detail(last: Option<&str>) -> &str {
    match last {
        Some(detail) => detail,
        None => "no driver result",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedRemovalFault<D, E> {
    Domain(D),
    Retry(E),
    Driver { error: E, transient: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedRemovalApply<W, D, E> {
    Commit(W),
    AbortDomain(D),
    AbortRetry(E),
    AbortUnavailable(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedRemovalOpen<S, E> {
    Opened(S),
    Retry(E),
    Unavailable(E),
}

/// Rule — A successful start supplies the original session scope. A failed
/// start retries only on its transient label and retains the driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures claimed_removal_open_result(observed, action)))]
pub fn claimed_removal_open<S, E>(
    observed: Result<S, (E, bool)>,
) -> ClaimedRemovalOpen<S, E> {
    match observed {
        Ok(scope) => ClaimedRemovalOpen::Opened(scope),
        Err((error, true)) => ClaimedRemovalOpen::Retry(error),
        Err((error, false)) => ClaimedRemovalOpen::Unavailable(error),
    }
}

/// Rule — Commit only applied removal. Abort failures and retain the exact domain
/// error, retryable driver detail or non-transient driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures claimed_removal_apply_result(observed, action)))]
pub fn claimed_removal_apply<W, D, E>(
    observed: Result<W, ClaimedRemovalFault<D, E>>,
) -> ClaimedRemovalApply<W, D, E> {
    match observed {
        Ok(workspace) => ClaimedRemovalApply::Commit(workspace),
        Err(ClaimedRemovalFault::Domain(error)) => ClaimedRemovalApply::AbortDomain(error),
        Err(ClaimedRemovalFault::Retry(error) | ClaimedRemovalFault::Driver {
            error,
            transient: true,
        }) => ClaimedRemovalApply::AbortRetry(error),
        Err(ClaimedRemovalFault::Driver { error, transient: false }) => {
            ClaimedRemovalApply::AbortUnavailable(error)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedRemovalCommit<E> {
    Return,
    Retry(E),
    Reconcile(E),
    Unavailable(E),
}

/// Rule — An unknown commit requires exact readback. Only an acknowledged retry
/// permits a new removal transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures claimed_removal_commit_result(observed, action)))]
pub fn claimed_removal_commit<E>(observed: CommitResolution<E>) -> ClaimedRemovalCommit<E> {
    match observed {
        CommitResolution::Committed => ClaimedRemovalCommit::Return,
        CommitResolution::Retry(error) => ClaimedRemovalCommit::Retry(error),
        CommitResolution::Unknown(error) => ClaimedRemovalCommit::Reconcile(error),
        CommitResolution::Failed(error) => ClaimedRemovalCommit::Unavailable(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedRemovalReadbackError<E, R> {
    Unknown(E),
    Read(R),
}

/// Rule — Keep the prepared Workspace only when its stored readback matches;
/// otherwise return the original uncertain-commit detail or the readback error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claimed_removal_readback_result(workspace, unknown, observed, result)))]
pub fn claimed_removal_readback<W, E, R>(
    workspace: W,
    unknown: E,
    observed: Result<bool, R>,
) -> Result<W, ClaimedRemovalReadbackError<E, R>> {
    match observed {
        Ok(true) => Ok(workspace),
        Ok(false) => Err(ClaimedRemovalReadbackError::Unknown(unknown)),
        Err(error) => Err(ClaimedRemovalReadbackError::Read(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimedOfflineRemoval<E> {
    Observed(WorkspaceStatus),
    ParentNotReady,
    Failed(E),
}

/// Rule — Only a Removed row completes offline work. Parent-not-ready stays
/// pending and other errors retain their original values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claimed_removal_outcome_result(observed, result)))]
pub fn claimed_removal_outcome<E>(observed: ClaimedOfflineRemoval<E>) -> Result<bool, E> {
    match observed {
        ClaimedOfflineRemoval::Observed(status) => Ok(matches!(status, WorkspaceStatus::Removed)),
        ClaimedOfflineRemoval::ParentNotReady => Ok(false),
        ClaimedOfflineRemoval::Failed(error) => Err(error),
    }
}

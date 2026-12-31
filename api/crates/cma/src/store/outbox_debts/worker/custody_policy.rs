//! Decisions between the guarded transaction, abort and exact readback.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StageStep<E> {
    Commit,
    Abort(Option<E>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_stage_result(staged, result)))]
pub fn custody_stage<E>(staged: Result<bool, E>) -> StageStep<E> {
    match staged {
        Ok(true) => StageStep::Commit,
        Ok(false) => StageStep::Abort(None),
        Err(error) => StageStep::Abort(Some(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StageFailure<E> {
    Superseded,
    Retryable(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AbortStep<E> {
    Superseded,
    Retry,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_abort_result(failure, retry_available, result)))]
pub fn custody_abort<E>(failure: Option<StageFailure<E>>, retry_available: bool) -> AbortStep<E> {
    match failure {
        None | Some(StageFailure::Superseded) => AbortStep::Superseded,
        Some(StageFailure::Retryable(_)) if retry_available => AbortStep::Retry,
        Some(StageFailure::Retryable(error) | StageFailure::Failed(error)) => {
            AbortStep::Failed(error)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommitStep<E> {
    Applied,
    Retry,
    Readback(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_commit_result(committed, retry_available, result)))]
pub fn custody_commit<E>(committed: CommitResolution<E>, retry_available: bool) -> CommitStep<E> {
    match committed {
        CommitResolution::Committed => CommitStep::Applied,
        CommitResolution::Retry(_) if retry_available => CommitStep::Retry,
        CommitResolution::Unknown(error) => CommitStep::Readback(error),
        CommitResolution::Retry(error) | CommitResolution::Failed(error) => {
            CommitStep::Failed(error)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_readback_result(found, unknown_error, result)))]
pub fn custody_readback<E>(found: bool, unknown_error: E) -> Result<(), E> {
    if found {
        Ok(())
    } else {
        Err(unknown_error)
    }
}

//! Observe commit replies and retain the authority of an exact ownership batch.

use super::{batch_write::RenewalBatchReceipt, renewal_diagnostics::RenewalDiagnostic, OwnershipError, RenewalBatch};
use mongodb::error::Error;
use std::future::Future;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("batch_commit_spec.rs");

/// Preserve the acknowledged commit or the driver's original retry error.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum BatchCommitAcknowledged<E> {
    Committed,
    Retry(E),
}

/// Preserve the distinction between absent confirmation and a definitive failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BatchCommitUnacknowledged<E> {
    Unknown(E),
    Failed(E),
}

pub type BatchCommit = BatchCommitAcknowledged<Error>;
pub type BatchCommitUnconfirmed = BatchCommitUnacknowledged<Error>;

/// Keep the observed error with the effect it permits.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BatchCommitAction<E> {
    Committed,
    Retry(E),
    ReadBack(E),
    Fail(E),
}

// Rule — Request readback only for an unknown commit. Retain the exact retry or terminal driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_commit_action_result(outcome, result)))]
pub fn batch_commit_action<E>(
    outcome: Result<BatchCommitAcknowledged<E>, BatchCommitUnacknowledged<E>>,
) -> BatchCommitAction<E> {
    match outcome {
        Ok(BatchCommitAcknowledged::Committed) => BatchCommitAction::Committed,
        Ok(BatchCommitAcknowledged::Retry(error)) => BatchCommitAction::Retry(error),
        Err(BatchCommitUnacknowledged::Unknown(error)) => BatchCommitAction::ReadBack(error),
        Err(BatchCommitUnacknowledged::Failed(error)) => BatchCommitAction::Fail(error),
    }
}

/// Rule — Confirm an uncertain commit only on affirmative readback. A missing receipt retains the original commit error, and a failed read retains its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_commit_readback_result(commit_error, observed, result)))]
pub fn settle_batch_commit<E, R>(
    commit_error: E,
    observed: Result<bool, R>,
) -> Result<Option<E>, R> {
    match observed {
        Ok(true) => Ok(None),
        Ok(false) => Ok(Some(commit_error)),
        Err(error) => Err(error),
    }
}

// formal: blocked — Apply batch_commit_action to the driver result and record driver diagnostics before the requested async majority read. Settle readback through settle_batch_commit. | batch_commit::batch_commit_reads_back_only_uncertain_results
pub async fn resolve_batch_commit<F, Fut>(
    outcome: Result<BatchCommit, BatchCommitUnconfirmed>,
    diagnostic: &mut RenewalDiagnostic<'_>,
    confirm_unknown: F,
) -> Result<BatchCommit, OwnershipError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<bool, OwnershipError>>,
{
    match batch_commit_action(outcome) {
        BatchCommitAction::Committed => Ok(BatchCommit::Committed),
        BatchCommitAction::Retry(error) => {
            diagnostic.driver_error(&error);
            Ok(BatchCommit::Retry(error))
        }
        BatchCommitAction::ReadBack(error) => {
            diagnostic.driver_error(&error);
            match settle_batch_commit(error, confirm_unknown().await)? {
                None => Ok(BatchCommit::Committed),
                Some(error) => Err(OwnershipError::Unavailable(error.to_string())),
            }
        }
        BatchCommitAction::Fail(error) => {
            diagnostic.driver_error(&error);
            Err(OwnershipError::Unavailable(error.to_string()))
        }
    }
}

/// Rule — Warn on a local transaction deadline or an unavailable store, retaining their distinct causes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_renewal_warning_result(observed, result)))]
pub fn batch_renewal_warning(
    observed: Result<Option<&OwnershipError>, ()>,
) -> Option<&'static str> {
    match observed {
        Ok(Some(OwnershipError::Unavailable(_))) => Some("store_unavailable"),
        Err(()) => Some("transaction_deadline"),
        _ => None,
    }
}

/// The completed batch and whether its receipt can count as a confirmed commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BatchRenewalFinal<Leases> {
    TimedOut,
    Rejected(OwnershipError),
    PartialMatchAborted,
    Confirmed(Leases),
}

// Rule — Preserve deadline, store failure and partial abort separately. Only a committed receipt confirms the batch and carries its exact leases.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_renewal_final_result(observed, result)))]
pub fn batch_renewal_final<Leases>(
    observed: Result<Result<RenewalBatchReceipt<Leases>, OwnershipError>, ()>,
) -> BatchRenewalFinal<Leases> {
    match observed {
        Err(()) => BatchRenewalFinal::TimedOut,
        Ok(Err(error)) => BatchRenewalFinal::Rejected(error),
        Ok(Ok(RenewalBatchReceipt::PartialMatchAborted)) => BatchRenewalFinal::PartialMatchAborted,
        Ok(Ok(RenewalBatchReceipt::Committed(leases))) => BatchRenewalFinal::Confirmed(leases),
    }
}

// formal: blocked — Project Tokio's elapsed result, record batch_renewal_warning, then execute batch_renewal_final and its metric effect. | batch_commit::batch_diagnostics_distinguish_timeout_store_failure_and_success
pub fn finalize_batch_renewal(
    result: Result<Result<RenewalBatch, OwnershipError>, tokio::time::error::Elapsed>,
    diagnostic: &mut RenewalDiagnostic<'_>,
) -> Result<RenewalBatch, OwnershipError> {
    let observed = result
        .as_ref()
        .map(|settlement| settlement.as_ref().err())
        .map_err(|_| ());
    diagnostic.finish(batch_renewal_warning(observed));
    match batch_renewal_final(result.map_err(|_| ())) {
        BatchRenewalFinal::TimedOut => Err(OwnershipError::Unavailable(
            "Agent ownership batch exceeded its deadline".into(),
        )),
        BatchRenewalFinal::Rejected(error) => Err(error),
        BatchRenewalFinal::PartialMatchAborted => Ok(RenewalBatch::PartialMatchAborted),
        BatchRenewalFinal::Confirmed(leases) => {
            metrics::counter!("cma_agent_ownership_batch_confirmed_total").increment(1);
            Ok(RenewalBatch::Committed(leases))
        }
    }
}

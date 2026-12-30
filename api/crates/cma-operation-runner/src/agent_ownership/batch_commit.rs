//! Observe commit replies and retain the authority of an exact ownership batch.

use super::{renewal_diagnostics::RenewalDiagnostic, OwnershipError, RenewalBatch};
use mongodb::error::Error;
use std::future::Future;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("batch_commit_spec.rs");

/// Preserve the acknowledged commit or the driver's original retry error.
#[derive(Debug)]
pub enum BatchCommit {
    Committed,
    Retry(Error),
}

/// Preserve the distinction between absent confirmation and a definitive failure.
pub enum BatchCommitUnconfirmed {
    Unknown(Error),
    Failed(Error),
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

// formal: blocked — Record driver diagnostics before awaiting the existing majority read. Settle its result through settle_batch_commit and preserve confirmed retries. | batch_commit::batch_commit_reads_back_only_uncertain_results
pub async fn resolve_batch_commit<F, Fut>(
    outcome: Result<BatchCommit, BatchCommitUnconfirmed>,
    diagnostic: &mut RenewalDiagnostic<'_>,
    confirm_unknown: F,
) -> Result<BatchCommit, OwnershipError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<bool, OwnershipError>>,
{
    match outcome {
        Ok(BatchCommit::Committed) => Ok(BatchCommit::Committed),
        Ok(BatchCommit::Retry(error)) => {
            diagnostic.driver_error(&error);
            Ok(BatchCommit::Retry(error))
        }
        Err(BatchCommitUnconfirmed::Unknown(error)) => {
            diagnostic.driver_error(&error);
            match settle_batch_commit(error, confirm_unknown().await)? {
                None => Ok(BatchCommit::Committed),
                Some(error) => Err(OwnershipError::Unavailable(error.to_string())),
            }
        }
        Err(BatchCommitUnconfirmed::Failed(error)) => {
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

// formal: blocked — Project Tokio's elapsed result into batch_renewal_warning and report a confirmed batch only after successful settlement. | batch_commit::batch_diagnostics_distinguish_timeout_store_failure_and_success
pub fn finalize_batch_renewal(
    result: Result<Result<RenewalBatch, OwnershipError>, tokio::time::error::Elapsed>,
    diagnostic: &mut RenewalDiagnostic<'_>,
) -> Result<RenewalBatch, OwnershipError> {
    let observed = result
        .as_ref()
        .map(|settlement| settlement.as_ref().err())
        .map_err(|_| ());
    diagnostic.finish(batch_renewal_warning(observed));
    let batch = result.map_err(|_| {
        OwnershipError::Unavailable("Agent ownership batch exceeded its deadline".into())
    })??;
    if matches!(batch, RenewalBatch::Committed(_)) {
        metrics::counter!("cma_agent_ownership_batch_confirmed_total").increment(1);
    }
    Ok(batch)
}
